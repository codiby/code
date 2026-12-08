//! Windows backend: a WebView2 controller hosted in the parent's `HWND`.
//!
//! WebView2 exposes Chromium's DevTools protocol directly
//! (`CallDevToolsProtocolMethod` / `GetDevToolsProtocolEventReceiver`), so
//! this backend uses real CDP for evaluation (`Runtime.evaluate` with
//! `awaitPromise`), input (`Input.dispatch*Event`, trusted), console
//! (`Runtime.consoleAPICalled` / `exceptionThrown`) and network (`Network.*`).
//! The injected `inject.js` still provides the ARIA snapshot and element
//! points, so snapshots match the macOS backend line for line.
//!
//! # Startup
//!
//! Creating a WebView2 environment and controller is asynchronous and its
//! callbacks arrive through the UI thread's message loop. [`WebView::new`]
//! therefore returns at once; every call made before the controller is ready
//! is queued and runs, in order, as soon as it is. Getters (`url`, `title`,
//! `is_loading`) answer `None` / `false` until then. Await
//! [`WebView::ready`] (or use [`WebView::create_async`]) to know when it is
//! up, or why it failed. Never block the UI thread waiting for it: the
//! callbacks that finish startup need that thread's message loop.
#![allow(clippy::missing_safety_doc)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::future::Future;
use std::ptr::NonNull;
use std::rc::Rc;

use ::windows::Win32::Foundation::{HGLOBAL, HWND, RECT, RPC_E_CHANGED_MODE};
use ::windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use ::windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, IStream, STREAM_SEEK_SET};
use ::windows::Win32::UI::HiDpi::GetDpiForWindow;
use ::windows::core::{HSTRING, PCWSTR, PWSTR};
use futures_channel::oneshot;
use serde_json::Value;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CallDevToolsProtocolMethodCompletedHandler,
    CapturePreviewCompletedHandler, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, ScriptDialogOpeningEventHandler, take_pwstr,
};

use crate::cdp::{self, Command, NetworkLog};
use crate::{Modifiers, MouseButton};
use crate::{ConsoleMessage, Dialog, DialogKind, Error, INJECT_JS, NetworkRequest, Rect, Result};

/// CDP events this backend listens to.
const EVENTS: &[&str] = &[
    "Runtime.consoleAPICalled",
    "Runtime.exceptionThrown",
    "Network.requestWillBeSent",
    "Network.requestServedFromCache",
    "Network.responseReceived",
    "Network.loadingFinished",
    "Network.loadingFailed",
];

fn werr(e: ::windows::core::Error) -> Error {
    Error(format!("WebView2: {e}"))
}

#[derive(Clone)]
struct Core {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

type Queued = Box<dyn FnOnce(std::result::Result<&Core, &str>)>;

enum State {
    Starting(Vec<Queued>),
    Ready(Core),
    Failed(String),
}

struct OpenDialog {
    dialog: Dialog,
    args: ICoreWebView2ScriptDialogOpeningEventArgs,
    deferral: ICoreWebView2Deferral,
}

enum Token {
    NavigationStarting(i64),
    NavigationCompleted(i64),
    ScriptDialogOpening(i64),
    DevTools(ICoreWebView2DevToolsProtocolEventReceiver, i64),
}

struct Shared {
    /// Changes on [`WebView::reparent`].
    parent: Cell<HWND>,
    state: RefCell<State>,
    frame: Cell<Rect>,
    visible: Cell<bool>,
    loading: Cell<bool>,
    console: RefCell<Vec<ConsoleMessage>>,
    network: RefCell<NetworkLog>,
    dialog: RefCell<Option<OpenDialog>>,
    tokens: RefCell<Vec<Token>>,
}

impl Shared {
    /// Runs `f` with the controller now if it is ready, or once it is.
    fn run(&self, f: impl FnOnce(std::result::Result<&Core, &str>) + 'static) {
        let now = {
            let mut st = self.state.borrow_mut();
            match &mut *st {
                State::Starting(q) => {
                    q.push(Box::new(f));
                    return;
                }
                State::Ready(core) => Ok(core.clone()),
                State::Failed(e) => Err(e.clone()),
            }
        };
        match &now {
            Ok(core) => f(Ok(core)),
            Err(e) => f(Err(e)),
        }
    }

    fn core(&self) -> Option<Core> {
        match &*self.state.borrow() {
            State::Ready(c) => Some(c.clone()),
            _ => None,
        }
    }

    /// Ends startup and drains the queue.
    fn finish(&self, result: std::result::Result<Core, String>) {
        let queued = {
            let mut st = self.state.borrow_mut();
            let next = match &result {
                Ok(c) => State::Ready(c.clone()),
                Err(e) => State::Failed(e.clone()),
            };
            match std::mem::replace(&mut *st, next) {
                State::Starting(q) => q,
                // Already finished (or closed): keep the first outcome.
                old => {
                    *st = old;
                    return;
                }
            }
        };
        for f in queued {
            match &result {
                Ok(core) => f(Ok(core)),
                Err(e) => f(Err(e)),
            }
        }
    }

    fn apply_bounds(&self, core: &Core) {
        let scale = match unsafe { GetDpiForWindow(self.parent.get()) } {
            0 => 1.0,
            dpi => dpi as f64 / 96.0,
        };
        let (left, top, right, bottom) = cdp::to_pixels(self.frame.get(), scale);
        let _ = unsafe { core.controller.SetBounds(RECT { left, top, right, bottom }) };
    }

    fn on_devtools_event(&self, method: &str, params: &Value) {
        if method.starts_with("Network.") {
            self.network.borrow_mut().apply(method, params);
        } else if let Some(m) = cdp::console_message(method, params) {
            self.console.borrow_mut().push(m);
        }
    }

    fn park(&self, d: OpenDialog) {
        // A dialog nobody answered yet is dismissed before the next replaces it.
        if let Some(old) = self.dialog.borrow_mut().replace(d) {
            let _ = unsafe { old.deferral.Complete() };
        }
    }
}

/// A one-shot reply that both a COM callback and the synchronous error path
/// can complete, whichever comes first.
struct Reply<T>(Rc<RefCell<Option<oneshot::Sender<Result<T>>>>>);

impl<T> Clone for Reply<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: 'static> Reply<T> {
    fn new() -> (Self, impl Future<Output = Result<T>> + 'static) {
        let (tx, rx) = oneshot::channel();
        (Self(Rc::new(RefCell::new(Some(tx)))), async move {
            rx.await.unwrap_or_else(|_| Err(Error("web view closed".into())))
        })
    }

    fn send(&self, v: Result<T>) {
        if let Some(tx) = self.0.borrow_mut().take() {
            let _ = tx.send(v);
        }
    }
}

/// Calls a CDP method; `done` gets the result object.
fn call(core: &Core, method: &str, params: &Value, done: impl FnOnce(Result<Value>) + 'static) {
    let slot: Rc<RefCell<Option<Box<dyn FnOnce(Result<Value>)>>>> = Rc::new(RefCell::new(Some(Box::new(done))));
    let cb = slot.clone();
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
        let out = match hr {
            Ok(()) => serde_json::from_str(&json).map_err(|e| Error(e.to_string())),
            Err(e) if json.is_empty() => Err(werr(e)),
            Err(_) => Err(Error(cdp::protocol_error(&json))),
        };
        if let Some(f) = cb.borrow_mut().take() {
            f(out);
        }
        Ok(())
    }));
    let started = unsafe {
        core.webview.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params.to_string()), &handler)
    };
    if let Err(e) = started {
        if let Some(f) = slot.borrow_mut().take() {
            f(Err(werr(e)));
        }
    }
}

/// Runs `cmds` one after the other (each waits for the previous reply, like
/// Puppeteer does), stopping at the first error.
fn call_chain(core: Core, mut cmds: VecDeque<Command>, done: Box<dyn FnOnce(Result<()>)>) {
    let Some((method, params)) = cmds.pop_front() else { return done(Ok(())) };
    let next = core.clone();
    call(&core, method, &params, move |r| match r {
        Ok(_) => call_chain(next, cmds, done),
        Err(e) => done(Err(e)),
    });
}

fn get_string(f: impl FnOnce(*mut PWSTR) -> ::windows::core::Result<()>) -> Option<String> {
    let mut p = PWSTR::null();
    f(&mut p).ok()?;
    Some(take_pwstr(p))
}

/// How input reaches the page. Kept for API parity with macOS: on Windows
/// both routes use CDP `Input.dispatch*Event`, which Chromium delivers as
/// trusted events hit-tested like real ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputRoute {
    View,
    Window,
}

pub struct WebView {
    shared: Rc<Shared>,
    pub input_route: InputRoute,
    /// Always `true`: WebView2 always has the CDP `Network` domain.
    pub network_supported: bool,
}

impl WebView {
    /// Creates the web view as a child of `parent` and returns immediately;
    /// see the module docs for how startup is queued.
    ///
    /// `frame` is in points (DIPs) relative to the parent's client area; it
    /// is scaled by the parent's DPI for WebView2, which wants pixels.
    ///
    /// The profile lives in `%CODIBY_WEBVIEW2_DATA_DIR%` if set, else
    /// `%LOCALAPPDATA%\Codiby\WebView2` (WebView2's default, next to the
    /// executable, is not writable under `Program Files`).
    ///
    /// # Safety
    /// `parent` must be a live `HWND`, and this must run on that window's UI
    /// thread, which must pump messages. COM is initialised on this thread
    /// as single-threaded (STA) if it is not already; an MTA thread fails.
    pub unsafe fn new(parent: NonNull<c_void>, frame: Rect) -> Result<Self> {
        unsafe { Self::with_jar(parent, frame, None) }
    }

    /// [`WebView::new`] with its own cookie jar: each named jar gets its own
    /// user data folder (`<profile>\\jars\\<name>`), so cookies and storage
    /// stay apart, as `WKWebsiteDataStore(forIdentifier:)` does on macOS.
    ///
    /// # Safety
    /// As for [`WebView::new`].
    pub unsafe fn with_jar(parent: NonNull<c_void>, frame: Rect, jar: Option<&str>) -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Err(Error("WebView2 needs an STA thread; this one is multithreaded".into()));
        }
        hr.ok().map_err(werr)?;

        let parent = HWND(parent.as_ptr());
        let shared = Rc::new(Shared {
            parent: Cell::new(parent),
            state: RefCell::new(State::Starting(Vec::new())),
            frame: Cell::new(frame),
            visible: Cell::new(true),
            loading: Cell::new(false),
            console: RefCell::default(),
            network: RefCell::default(),
            dialog: RefCell::default(),
            tokens: RefCell::default(),
        });

        let weak = Rc::downgrade(&shared);
        let on_env = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
            let Some(shared) = weak.upgrade() else { return Ok(()) };
            match hr.and_then(|()| env.ok_or_else(|| ::windows::core::Error::from(::windows::Win32::Foundation::E_POINTER))) {
                Ok(env) => create_controller(&shared, &env),
                Err(e) => shared.finish(Err(werr(e).0)),
            }
            Ok(())
        }));
        let data_dir = data_dir()
            .map(|base| match jar.filter(|j| !j.is_empty()) {
                Some(j) => format!("{base}\\jars\\{}", sanitize_jar(j)),
                None => base,
            })
            .map(HSTRING::from);
        let data_ptr = data_dir.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                data_ptr,
                None::<&ICoreWebView2EnvironmentOptions>,
                &on_env,
            )
        }
        .map_err(werr)?;

        Ok(Self { shared, input_route: InputRoute::View, network_supported: true })
    }

    /// [`WebView::new`], resolved once the controller is ready.
    ///
    /// # Safety
    /// As for [`WebView::new`].
    pub unsafe fn create_async(parent: NonNull<c_void>, frame: Rect) -> impl Future<Output = Result<Self>> + 'static {
        let wv = unsafe { Self::new(parent, frame) };
        async move {
            let wv = wv?;
            wv.ready().await?;
            Ok(wv)
        }
    }

    /// Resolves when the controller is up (or with the reason it failed).
    pub fn ready(&self) -> impl Future<Output = Result<()>> + 'static {
        let (reply, fut) = Reply::new();
        self.shared.run(move |core| reply.send(core.map(|_| ()).map_err(|e| Error(e.to_owned()))));
        fut
    }

    pub fn set_frame(&self, frame: Rect) {
        self.shared.frame.set(frame);
        if let Some(core) = self.shared.core() {
            self.shared.apply_bounds(&core);
        }
    }

    /// Moves the view into another `HWND` (another window's, say) at
    /// `frame` in it, with `ICoreWebView2Controller::put_ParentWindow`: the
    /// same controller and page, so nothing reloads. Before the controller
    /// is up, it is simply created in the new parent.
    ///
    /// # Safety
    /// `parent` must be a live `HWND` on this UI thread.
    pub unsafe fn reparent(&self, parent: NonNull<c_void>, frame: Rect) -> Result<()> {
        let hwnd = HWND(parent.as_ptr());
        self.shared.parent.set(hwnd);
        self.shared.frame.set(frame);
        if let Some(core) = self.shared.core() {
            unsafe { core.controller.SetParentWindow(hwnd) }.map_err(werr)?;
            self.shared.apply_bounds(&core);
        }
        Ok(())
    }

    /// The `HWND` the view is hosted in.
    pub fn parent(&self) -> Option<NonNull<c_void>> {
        NonNull::new(self.shared.parent.get().0)
    }

    pub fn is_visible(&self) -> bool {
        self.shared.visible.get()
    }

    /// Rounded corners are a macOS-only touch; WebView2 keeps square ones.
    pub fn set_corner_radius(&self, _radius: f64) {}

    pub fn set_visible(&self, visible: bool) {
        self.shared.visible.set(visible);
        if let Some(core) = self.shared.core() {
            let _ = unsafe { core.controller.SetIsVisible(visible) };
        }
    }

    pub fn navigate(&self, url: &str) -> Result<()> {
        if !cdp::has_scheme(url) {
            return Err(Error(format!("bad url: {url}")));
        }
        let url = HSTRING::from(url);
        self.shared.run(move |core| {
            if let Ok(core) = core {
                let _ = unsafe { core.webview.Navigate(&url) };
            }
        });
        Ok(())
    }

    pub fn load_html(&self, html: &str) -> Result<()> {
        let html = HSTRING::from(html);
        self.shared.run(move |core| {
            if let Ok(core) = core {
                let _ = unsafe { core.webview.NavigateToString(&html) };
            }
        });
        Ok(())
    }

    pub fn url(&self) -> Option<String> {
        let core = self.shared.core()?;
        get_string(|p| unsafe { core.webview.Source(p) }).filter(|s| !s.is_empty())
    }

    pub fn title(&self) -> Option<String> {
        let core = self.shared.core()?;
        get_string(|p| unsafe { core.webview.DocumentTitle(p) })
    }

    pub fn is_loading(&self) -> bool {
        self.shared.loading.get()
    }

    pub fn go_back(&self) {
        self.shared.run(|core| {
            if let Ok(core) = core {
                let _ = unsafe { core.webview.GoBack() };
            }
        });
    }

    pub fn go_forward(&self) {
        self.shared.run(|core| {
            if let Ok(core) = core {
                let _ = unsafe { core.webview.GoForward() };
            }
        });
    }

    pub fn can_go_back(&self) -> bool {
        let Some(core) = self.shared.core() else { return false };
        let mut b = ::windows::core::BOOL::default();
        unsafe { core.webview.CanGoBack(&mut b) }.is_ok() && b.as_bool()
    }

    pub fn can_go_forward(&self) -> bool {
        let Some(core) = self.shared.core() else { return false };
        let mut b = ::windows::core::BOOL::default();
        unsafe { core.webview.CanGoForward(&mut b) }.is_ok() && b.as_bool()
    }

    pub fn reload(&self) {
        self.shared.run(|core| {
            if let Ok(core) = core {
                let _ = unsafe { core.webview.Reload() };
            }
        });
    }

    /// Calls a CDP method on the page and returns its result object.
    fn cdp(&self, (method, params): Command) -> impl Future<Output = Result<Value>> + 'static {
        let (reply, fut) = Reply::new();
        self.shared.run(move |core| match core {
            Ok(core) => {
                let r = reply.clone();
                call(core, method, &params, move |v| r.send(v));
            }
            Err(e) => reply.send(Err(Error(e.to_owned()))),
        });
        fut
    }

    /// Runs input commands in order. Starts at once (or when ready); the
    /// returned future only reports the outcome.
    fn input(&self, cmds: Vec<Command>, focus: bool) -> impl Future<Output = Result<()>> + 'static {
        let (reply, fut) = Reply::new();
        self.shared.run(move |core| match core {
            Ok(core) => {
                if focus {
                    let _ = unsafe { core.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
                }
                call_chain(core.clone(), cmds.into(), Box::new(move |r| reply.send(r)));
            }
            Err(e) => reply.send(Err(Error(e.to_owned()))),
        });
        fut
    }

    /// Runs `body` as the body of an async function in the page and returns
    /// what it returns, through JSON (CDP `Runtime.evaluate`, awaited).
    pub fn evaluate(&self, body: &str) -> impl Future<Output = Result<Value>> + 'static {
        let f = self.cdp(cdp::evaluate_command(body));
        async move { cdp::evaluate_result(&f.await?) }
    }

    /// The page as an ARIA tree, each actionable node tagged `[ref=eN]`.
    pub fn snapshot(&self) -> impl Future<Output = Result<String>> + 'static {
        let f = self.evaluate("return window.__cb.snapshot();");
        async move { Ok(f.await?.as_str().unwrap_or_default().to_owned()) }
    }

    /// Clicks the element behind `r` with a trusted CDP mouse press/release.
    pub async fn click(&self, r: &str) -> Result<()> {
        self.click_with(r, MouseButton::Left, false).await
    }

    /// Clicks with any button; `double` adds a second press with click count 2.
    pub async fn click_with(&self, r: &str, button: MouseButton, double: bool) -> Result<()> {
        let (x, y) = self.point_of(r).await?;
        self.input(cdp::click_commands_with(x, y, button, double), false).await
    }

    /// Moves the pointer over the element behind `r`.
    pub async fn hover(&self, r: &str) -> Result<()> {
        let (x, y) = self.point_of(r).await?;
        self.input(vec![cdp::move_command(x, y)], false).await
    }

    /// Focuses the element behind `r` without clicking it.
    pub async fn focus(&self, r: &str) -> Result<()> {
        self.input(Vec::new(), true).await?;
        self.evaluate(&format!("window.__cb.el({}).focus(); return true;", Value::from(r))).await.map(|_| ())
    }

    async fn point_of(&self, r: &str) -> Result<(f64, f64)> {
        let p = self.evaluate(&format!("return window.__cb.point({});", Value::from(r))).await?;
        Ok((p["x"].as_f64().unwrap_or(0.), p["y"].as_f64().unwrap_or(0.)))
    }

    /// [`WebView::click_at`] with any button, optionally a double click.
    pub fn click_at_with(&self, x: f64, y: f64, button: MouseButton, double: bool) -> Result<()> {
        drop(self.input(cdp::click_commands_with(x, y, button, double), false));
        Ok(())
    }

    /// Clicks at `(x, y)` in the page's viewport (CSS px). The events are
    /// dispatched asynchronously; protocol errors are not reported here.
    pub fn click_at(&self, x: f64, y: f64) -> Result<()> {
        drop(self.input(cdp::click_commands(x, y), false));
        Ok(())
    }

    /// Types `text` into the focused element: a CDP key down/up per ASCII
    /// character, `Input.insertText` for the rest. Dispatched asynchronously.
    pub fn type_text(&self, text: &str) -> Result<()> {
        let cmds = text.chars().flat_map(cdp::char_commands).collect();
        drop(self.input(cmds, true));
        Ok(())
    }

    /// Presses a named key (see [`crate::KEYS`]) or a single character.
    pub fn press_key(&self, name: &str) -> Result<()> {
        self.press_key_with(name, Modifiers::default())
    }

    /// Presses a key with modifiers held, e.g. from [`crate::parse_key_combo`].
    pub fn press_key_with(&self, name: &str, mods: Modifiers) -> Result<()> {
        let cmds = cdp::key_commands_with(name, mods)?;
        drop(self.input(cmds, true));
        Ok(())
    }

    pub fn console_messages(&self) -> Vec<ConsoleMessage> {
        self.shared.console.borrow().clone()
    }

    pub fn network_requests(&self) -> Vec<NetworkRequest> {
        self.shared.network.borrow().rows.clone()
    }

    pub fn clear_network_requests(&self) {
        self.shared.network.borrow_mut().rows.clear();
    }

    pub fn network_fingerprint(&self) -> (usize, usize) {
        let net = self.shared.network.borrow();
        let finished = net.rows.iter().filter(|r| r.finished).count();
        (net.rows.len(), finished)
    }

    pub fn pending_dialog(&self) -> Option<Dialog> {
        self.shared.dialog.borrow().as_ref().map(|d| d.dialog.clone())
    }

    /// Accepts or dismisses the open dialog; `text` answers a prompt.
    pub fn handle_dialog(&self, accept: bool, text: Option<&str>) -> Result<Dialog> {
        let d = self.shared.dialog.borrow_mut().take().ok_or_else(|| Error("no dialog is open".into()))?;
        unsafe {
            if accept {
                if d.dialog.kind == DialogKind::Prompt {
                    d.args.SetResultText(&HSTRING::from(text.unwrap_or(""))).map_err(werr)?;
                }
                d.args.Accept().map_err(werr)?;
            }
            d.deferral.Complete().map_err(werr)?;
        }
        Ok(d.dialog)
    }

    /// PNG of the visible page (`CapturePreview`).
    pub fn screenshot(&self) -> impl Future<Output = Result<Vec<u8>>> + 'static {
        let (reply, fut) = Reply::new();
        self.shared.run(move |core| {
            let core = match core {
                Ok(c) => c,
                Err(e) => return reply.send(Err(Error(e.to_owned()))),
            };
            let stream = match unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) } {
                Ok(s) => s,
                Err(e) => return reply.send(Err(werr(e))),
            };
            let (r, s) = (reply.clone(), stream.clone());
            let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
                r.send(hr.map_err(werr).and_then(|()| read_stream(&s)));
                Ok(())
            }));
            let started =
                unsafe { core.webview.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) };
            if let Err(e) = started {
                reply.send(Err(werr(e)));
            }
        });
        fut
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        let shared = &self.shared;
        if let Some(d) = shared.dialog.borrow_mut().take() {
            let _ = unsafe { d.deferral.Complete() };
        }
        let core = shared.core();
        shared.finish(Err("web view closed".into()));
        *shared.state.borrow_mut() = State::Failed("web view closed".into());
        if let Some(core) = core {
            for t in shared.tokens.borrow_mut().drain(..) {
                let _ = unsafe {
                    match t {
                        Token::NavigationStarting(t) => core.webview.remove_NavigationStarting(t),
                        Token::NavigationCompleted(t) => core.webview.remove_NavigationCompleted(t),
                        Token::ScriptDialogOpening(t) => core.webview.remove_ScriptDialogOpening(t),
                        Token::DevTools(rx, t) => rx.remove_DevToolsProtocolEventReceived(t),
                    }
                };
            }
            let _ = unsafe { core.controller.Close() };
        }
    }
}

/// A jar name made safe as one path component.
fn sanitize_jar(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

fn data_dir() -> Option<String> {
    if let Some(d) = std::env::var_os("CODIBY_WEBVIEW2_DATA_DIR") {
        return Some(d.to_string_lossy().into_owned());
    }
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(format!("{}\\Codiby\\WebView2", base.to_string_lossy()))
}

fn create_controller(shared: &Rc<Shared>, env: &ICoreWebView2Environment) {
    let weak = Rc::downgrade(shared);
    let on_controller = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, controller| {
        let controller =
            match hr.and_then(|()| controller.ok_or_else(|| ::windows::core::Error::from(::windows::Win32::Foundation::E_POINTER))) {
                Ok(c) => c,
                Err(e) => {
                    if let Some(shared) = weak.upgrade() {
                        shared.finish(Err(werr(e).0));
                    }
                    return Ok(());
                }
            };
        let Some(shared) = weak.upgrade() else {
            // The WebView was dropped while starting.
            let _ = unsafe { controller.Close() };
            return Ok(());
        };
        if let Err(e) = setup(&shared, controller) {
            shared.finish(Err(e.0));
        }
        Ok(())
    }));
    if let Err(e) = unsafe { env.CreateCoreWebView2Controller(shared.parent.get(), &on_controller) } {
        shared.finish(Err(werr(e).0));
    }
}

/// Wires the events, injects the script and enables the CDP domains; the
/// queue drains only after all of that, so the first navigation is fully
/// observed.
fn setup(shared: &Rc<Shared>, controller: ICoreWebView2Controller) -> Result<()> {
    let webview = unsafe { controller.CoreWebView2() }.map_err(werr)?;
    let core = Core { controller, webview };
    unsafe {
        let settings = core.webview.Settings().map_err(werr)?;
        settings.SetAreDefaultScriptDialogsEnabled(false).map_err(werr)?;
        settings.SetAreDevToolsEnabled(true).map_err(werr)?;
        core.controller.SetIsVisible(shared.visible.get()).map_err(werr)?;
    }
    shared.apply_bounds(&core);

    let mut tokens = Vec::new();
    let w = Rc::downgrade(shared);
    let starting = NavigationStartingEventHandler::create(Box::new(move |_, _| {
        if let Some(s) = w.upgrade() {
            s.loading.set(true);
        }
        Ok(())
    }));
    let w = Rc::downgrade(shared);
    let completed = NavigationCompletedEventHandler::create(Box::new(move |_, _| {
        if let Some(s) = w.upgrade() {
            s.loading.set(false);
        }
        Ok(())
    }));
    let w = Rc::downgrade(shared);
    let dialog = ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| {
        if let (Some(s), Some(args)) = (w.upgrade(), args) {
            if let Some(d) = open_dialog(args) {
                s.park(d);
            }
        }
        Ok(())
    }));
    unsafe {
        let mut t = 0;
        core.webview.add_NavigationStarting(&starting, &mut t).map_err(werr)?;
        tokens.push(Token::NavigationStarting(t));
        core.webview.add_NavigationCompleted(&completed, &mut t).map_err(werr)?;
        tokens.push(Token::NavigationCompleted(t));
        core.webview.add_ScriptDialogOpening(&dialog, &mut t).map_err(werr)?;
        tokens.push(Token::ScriptDialogOpening(t));
    }
    for &event in EVENTS {
        let rx = unsafe { core.webview.GetDevToolsProtocolEventReceiver(&HSTRING::from(event)) }.map_err(werr)?;
        let w = Rc::downgrade(shared);
        let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let (Some(s), Some(args)) = (w.upgrade(), args) else { return Ok(()) };
            let json = get_string(|p| unsafe { args.ParameterObjectAsJson(p) }).unwrap_or_default();
            if let Ok(params) = serde_json::from_str::<Value>(&json) {
                s.on_devtools_event(event, &params);
            }
            Ok(())
        }));
        let mut t = 0;
        unsafe { rx.add_DevToolsProtocolEventReceived(&handler, &mut t) }.map_err(werr)?;
        tokens.push(Token::DevTools(rx, t));
    }
    shared.tokens.borrow_mut().extend(tokens);

    // Script first (it must be registered before the first navigation), then
    // Runtime and Network; each step waits for the previous one.
    let w = Rc::downgrade(shared);
    let c = core.clone();
    let on_script = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |hr, _id| {
        let Some(s) = w.upgrade() else { return Ok(()) };
        if let Err(e) = hr {
            s.finish(Err(werr(e).0));
            return Ok(());
        }
        let cmds: VecDeque<Command> =
            [("Runtime.enable", Value::Object(Default::default())), ("Network.enable", Value::Object(Default::default()))]
                .into();
        let w = Rc::downgrade(&s);
        let ready = c.clone();
        call_chain(
            c.clone(),
            cmds,
            Box::new(move |r| {
                if let Some(s) = w.upgrade() {
                    s.finish(r.map(|()| ready).map_err(|e| e.0));
                }
            }),
        );
        Ok(())
    }));
    unsafe { core.webview.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(INJECT_JS), &on_script) }.map_err(werr)?;
    Ok(())
}

fn open_dialog(args: ICoreWebView2ScriptDialogOpeningEventArgs) -> Option<OpenDialog> {
    let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
    unsafe { args.Kind(&mut kind) }.ok()?;
    let kind = match kind {
        COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => DialogKind::Alert,
        COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT => DialogKind::Prompt,
        // `beforeunload` is a leave/stay question: closest to a confirm.
        _ => DialogKind::Confirm,
    };
    let message = get_string(|p| unsafe { args.Message(p) }).unwrap_or_default();
    let default_text = if kind == DialogKind::Prompt { get_string(|p| unsafe { args.DefaultText(p) }) } else { None };
    let deferral = unsafe { args.GetDeferral() }.ok()?;
    Some(OpenDialog { dialog: Dialog { kind, message, default_text }, args, deferral })
}

fn read_stream(stream: &IStream) -> Result<Vec<u8>> {
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None) }.map_err(werr)?;
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        let hr = unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) };
        hr.ok().map_err(werr)?;
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
    }
    if out.is_empty() {
        return Err(Error("empty capture".into()));
    }
    Ok(out)
}
