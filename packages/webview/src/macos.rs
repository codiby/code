//! macOS backend: a `WKWebView` added as a subview of the host's `NSView`.
#![allow(unused_unsafe)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::future::Future;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::{DynBlock, RcBlock};
use futures_channel::oneshot;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType, NSImage, NSResponder,
    NSView,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSDictionary, NSError, NSHTTPURLResponse, NSProcessInfo, NSString, NSURL, NSURLRequest, NSURLResponse, NSUUID, ns_string,
};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKScriptMessage, WKScriptMessageHandler, WKUIDelegate, WKUserContentController,
    WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration,
};
use serde_json::Value;

use crate::{ConsoleMessage, Dialog, DialogKind, Error, INJECT_JS, Modifiers, MouseButton, NetworkRequest, Rect, Result, now_ms};

/// Who may make the web view first responder, and whom to give keyboard
/// input back to after this side drove it.
#[derive(Default)]
struct FocusState {
    /// Set while this side makes the view first responder on purpose.
    allow: Cell<bool>,
    /// The responder synthetic input took the keys from, given them back
    /// shortly after (WebKit still has the keys in flight when the call
    /// returns). Cleared by a person pressing in the page.
    restore_to: RefCell<Option<Retained<NSResponder>>>,
}

define_class!(
    /// A `WKWebView` that takes keyboard input only when asked: a press on
    /// it, or this side driving it. A page focusing one of its own fields
    /// (`autofocus`, `el.focus()`) would otherwise make WebKit take first
    /// responder from the host, and the host's keys would land in the page.
    #[unsafe(super(WKWebView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CodibyWKWebView"]
    #[ivars = FocusState]
    struct GuardedWebView;

    impl GuardedWebView {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> Bool {
            let pressed = self.pressed_now();
            if !self.ivars().allow.get() && !pressed {
                // AppKit has already taken first responder from the host and
                // leaves it with the window: the host gets it back next turn.
                unsafe {
                    let _: () = msg_send![self, performSelector: sel!(codibyRestoreHost), withObject: std::ptr::null::<AnyObject>(), afterDelay: 0.0f64];
                }
                return Bool::NO;
            }
            if pressed {
                // A person chose the page: it keeps the keys.
                self.ivars().restore_to.borrow_mut().take();
            }
            unsafe { msg_send![super(self), becomeFirstResponder] }
        }

        #[unsafe(method(codibyRestoreHost))]
        fn restore_host(&self) {
            let (Some(w), Some(parent)) = (self.window(), unsafe { self.superview() }) else { return };
            let window_has_it = w.firstResponder().is_none_or(|r| std::ptr::eq(Retained::as_ptr(&r).cast::<c_void>(), Retained::as_ptr(&w).cast()));
            if window_has_it {
                w.makeFirstResponder(Some(&parent));
            }
        }

        #[unsafe(method(codibyRestoreFocus))]
        fn restore_focus(&self) {
            let Some(prev) = self.ivars().restore_to.borrow_mut().take() else { return };
            let Some(w) = self.window() else { return };
            if view_has_focus(self) {
                w.makeFirstResponder(Some(&prev));
            }
        }
    }
);

impl GuardedWebView {
    fn new(mtm: MainThreadMarker, frame: CGRect, config: &WKWebViewConfiguration) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FocusState::default());
        unsafe { msg_send![super(this), initWithFrame: frame, configuration: config] }
    }

    /// Whether the event being handled is a mouse press on this view.
    fn pressed_now(&self) -> bool {
        let Some(ev) = NSApplication::sharedApplication(self.mtm()).currentEvent() else { return false };
        if !matches!(ev.r#type(), NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown) {
            return false;
        }
        let Some(w) = self.window() else { return false };
        if ev.windowNumber() != w.windowNumber() {
            return false;
        }
        let p = self.convertPoint_fromView(ev.locationInWindow(), None);
        let b = self.bounds();
        p.x >= b.origin.x && p.y >= b.origin.y && p.x < b.origin.x + b.size.width && p.y < b.origin.y + b.size.height
    }

    /// Gives the keys back to `restore_to` once WebKit is done with the
    /// synthetic ones (re-armed by every call).
    fn restore_focus_soon(&self) {
        unsafe {
            let _: () = msg_send![objc2::class!(NSObject), cancelPreviousPerformRequestsWithTarget: self, selector: sel!(codibyRestoreFocus), object: std::ptr::null::<AnyObject>()];
            let _: () = msg_send![self, performSelector: sel!(codibyRestoreFocus), withObject: std::ptr::null::<AnyObject>(), afterDelay: 0.3f64];
        }
    }
}

/// Whether `view` (or something inside it) is its window's first responder.
fn view_has_focus(view: &NSView) -> bool {
    let Some(w) = view.window() else { return false };
    let Some(r) = w.firstResponder() else { return false };
    match r.downcast_ref::<NSView>() {
        Some(v) => unsafe { v.isDescendantOf(view) },
        None => false,
    }
}

enum Reply {
    Alert(RcBlock<dyn Fn()>),
    Confirm(RcBlock<dyn Fn(Bool)>),
    Prompt(RcBlock<dyn Fn(*mut NSString)>),
}

#[derive(Default)]
struct Shared {
    console: RefCell<Vec<ConsoleMessage>>,
    network: RefCell<Vec<NetworkRequest>>,
    dialog: RefCell<Option<(Dialog, Reply)>>,
}

impl Shared {
    /// A Resource Timing entry. The load delegate reports the start of every
    /// network load before the entry (which lands at `responseEnd`), so a
    /// matching delegate row means "already seen"; no row means the response
    /// came from the HTTP cache without touching the network.
    fn merge_resource_timing(&self, v: &Value) {
        let Some(url) = v.get("url").and_then(Value::as_str) else { return };
        let mut net = self.network.borrow_mut();
        if let Some(r) = net.iter_mut().rev().find(|r| r.url == url && !r.timing_seen) {
            r.timing_seen = true;
            return;
        }
        let initiator = v.get("initiator").and_then(Value::as_str).unwrap_or("other");
        let resource_type = match initiator {
            "navigation" => "Document",
            "fetch" => "Fetch",
            "xmlhttprequest" => "XMLHTTPRequest",
            "script" => "Script",
            "link" | "css" => "Stylesheet",
            "img" | "image" => "Image",
            "video" | "audio" => "Media",
            "beacon" => "Beacon",
            _ => "Other",
        };
        let id = u64::MAX - net.len() as u64;
        net.push(NetworkRequest {
            id,
            method: "GET".into(),
            url: url.to_owned(),
            resource_type: resource_type.into(),
            status: v.get("status").and_then(Value::as_i64),
            // No network load preceded it, so the HTTP cache answered. WebKit
            // exposes neither `responseStatus` nor `transferSize` here.
            from_cache: true,
            finished: true,
            timing_seen: true,
            ts: now_ms(),
            end_ts: Some(now_ms()),
            ..Default::default()
        });
    }

    fn with_request(&self, id: u64, f: impl FnOnce(&mut NetworkRequest)) {
        let mut net = self.network.borrow_mut();
        if let Some(r) = net.iter_mut().rev().find(|r| r.id == id) {
            f(r);
        }
    }

    fn merge_network_body(&self, v: &Value) {
        let Some(url) = v.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) else {
            return;
        };
        let method = v.get("method").and_then(Value::as_str).unwrap_or("");
        let req_body = v.get("requestBody").and_then(Value::as_str).map(str::to_owned);
        let res_body = v.get("responseBody").and_then(Value::as_str).map(str::to_owned);
        let mut net = self.network.borrow_mut();
        let idx = net
            .iter()
            .rposition(|r| r.url == url && (method.is_empty() || r.method.eq_ignore_ascii_case(method)))
            .or_else(|| net.iter().rposition(|r| r.url == url));
        if let Some(i) = idx {
            let r = &mut net[i];
            if let Some(b) = req_body {
                if r.request_body.is_none() {
                    r.request_body = Some(b);
                }
            }
            if let Some(b) = res_body {
                r.response_body = Some(b);
            }
        }
    }
}

/// `_WKResourceLoadInfoResourceType`, in declaration order (WebKit's
/// `_WKResourceLoadInfo.h`).
fn resource_type(v: isize) -> &'static str {
    match v {
        0 => "ApplicationManifest",
        1 => "Beacon",
        2 => "CSPReport",
        3 => "Document",
        4 => "Image",
        5 => "Fetch",
        6 => "Font",
        7 => "Media",
        8 => "Object",
        9 => "Ping",
        10 => "Script",
        11 => "Stylesheet",
        12 => "XMLHTTPRequest",
        13 => "XSLT",
        _ => "Other",
    }
}

fn ns(s: Option<Retained<NSString>>) -> Option<String> {
    s.map(|s| s.to_string())
}

define_class!(
    // One object plays every delegate role: script messages, UI (dialogs) and
    // the private resource-load delegate.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CodibyWebViewHandler"]
    #[ivars = Rc<Shared>]
    struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    unsafe impl WKScriptMessageHandler for Handler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _c: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let Ok(text) = body.downcast::<NSString>() else { return };
            let Ok(v) = serde_json::from_str::<Value>(&text.to_string()) else { return };
            match v.get("kind").and_then(Value::as_str) {
                Some("console") => {
                    if let Ok(m) = serde_json::from_value::<ConsoleMessage>(v) {
                        self.ivars().console.borrow_mut().push(m);
                    }
                }
                Some("resource") => self.ivars().merge_resource_timing(&v),
                Some("net_body") => self.ivars().merge_network_body(&v),
                _ => {}
            }
        }
    }

    unsafe impl WKUIDelegate for Handler {
        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(&self, _wv: &WKWebView, message: &NSString, _f: &WKFrameInfo, done: &DynBlock<dyn Fn()>) {
            let d = Dialog { kind: DialogKind::Alert, message: message.to_string(), default_text: None };
            self.park(d, Reply::Alert(done.copy()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(&self, _wv: &WKWebView, message: &NSString, _f: &WKFrameInfo, done: &DynBlock<dyn Fn(Bool)>) {
            let d = Dialog { kind: DialogKind::Confirm, message: message.to_string(), default_text: None };
            self.park(d, Reply::Confirm(done.copy()));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            _wv: &WKWebView,
            prompt: &NSString,
            default_text: Option<&NSString>,
            _f: &WKFrameInfo,
            done: &DynBlock<dyn Fn(*mut NSString)>,
        ) {
            let d = Dialog {
                kind: DialogKind::Prompt,
                message: prompt.to_string(),
                default_text: default_text.map(|s| s.to_string()),
            };
            self.park(d, Reply::Prompt(done.copy()));
        }
    }

    // `_WKResourceLoadDelegate` (WebKit SPI): every request the page makes,
    // the document included.
    impl Handler {
        #[unsafe(method(webView:resourceLoad:didSendRequest:))]
        fn net_send(&self, _wv: &AnyObject, load: &AnyObject, request: &NSURLRequest) {
            let id: u64 = unsafe { msg_send![load, resourceLoadID] };
            let kind: isize = unsafe { msg_send![load, resourceType] };
            let cached: Bool = unsafe { msg_send![load, loadedFromCache] };
            let url = unsafe { request.URL() }.and_then(|u| ns(unsafe { u.absoluteString() })).unwrap_or_default();
            let method = ns(unsafe { request.HTTPMethod() }).unwrap_or_else(|| "GET".into());
            let request_headers = headers_from_ns_dict(unsafe { request.allHTTPHeaderFields() });
            let request_body = unsafe { request.HTTPBody() }.and_then(|data| {
                let slice = unsafe { data.as_bytes_unchecked() };
                if slice.is_empty() || slice.len() > 160 * 1024 {
                    return None;
                }
                Some(String::from_utf8_lossy(slice).into_owned())
            });
            self.ivars().network.borrow_mut().push(NetworkRequest {
                id,
                method,
                url,
                resource_type: resource_type(kind).into(),
                from_cache: cached.as_bool(),
                ts: now_ms(),
                request_headers,
                request_body,
                ..Default::default()
            });
        }

        #[unsafe(method(webView:resourceLoad:didReceiveResponse:))]
        fn net_response(&self, _wv: &AnyObject, load: &AnyObject, response: &NSURLResponse) {
            let id: u64 = unsafe { msg_send![load, resourceLoadID] };
            let (status, mime, content_length, response_headers) = response_info(response);
            self.ivars().with_request(id, |r| {
                r.status = status;
                r.mime_type = mime;
                if content_length.is_some() {
                    r.content_length = content_length;
                }
                if !response_headers.is_empty() {
                    r.response_headers = response_headers;
                }
            });
        }

        #[unsafe(method(webView:resourceLoad:didCompleteWithError:response:))]
        fn net_complete(&self, _wv: &AnyObject, load: &AnyObject, error: Option<&NSError>, response: Option<&NSURLResponse>) {
            let id: u64 = unsafe { msg_send![load, resourceLoadID] };
            let info = response.map(response_info);
            let err = error.map(|e| e.localizedDescription().to_string());
            self.ivars().with_request(id, |r| {
                if let Some((status, mime, content_length, response_headers)) = info {
                    r.status = r.status.or(status);
                    r.mime_type = r.mime_type.take().or(mime);
                    if r.content_length.is_none() {
                        r.content_length = content_length;
                    }
                    if r.response_headers.is_empty() && !response_headers.is_empty() {
                        r.response_headers = response_headers;
                    }
                }
                r.error = err;
                r.finished = true;
                r.end_ts = Some(now_ms());
            });
        }
    }
);

fn headers_from_ns_dict(dict: Option<Retained<NSDictionary<NSString, NSString>>>) -> Vec<(String, String)> {
    let Some(dict) = dict else { return Vec::new() };
    let (keys, vals) = dict.to_vecs();
    let mut out: Vec<(String, String)> = keys.into_iter().zip(vals).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    out.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    out
}

fn any_headers_from_ns_dict(dict: &NSDictionary) -> Vec<(String, String)> {
    let (keys, vals) = dict.to_vecs();
    let mut out: Vec<(String, String)> = keys
        .into_iter()
        .zip(vals)
        .map(|(k, v)| {
            let ks: Retained<NSString> = unsafe { msg_send![&*k, description] };
            let vs: Retained<NSString> = unsafe { msg_send![&*v, description] };
            (ks.to_string(), vs.to_string())
        })
        .collect();
    out.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    out
}

fn response_info(response: &NSURLResponse) -> (Option<i64>, Option<String>, Option<i64>, Vec<(String, String)>) {
    let mime = ns(unsafe { response.MIMEType() });
    let expected = unsafe { response.expectedContentLength() };
    let content_length = (expected >= 0).then_some(expected);
    let (status, headers) = match response.downcast_ref::<NSHTTPURLResponse>() {
        Some(h) => {
            let dict = unsafe { h.allHeaderFields() };
            (Some(unsafe { h.statusCode() } as i64), any_headers_from_ns_dict(&dict))
        }
        None => (None, Vec::new()),
    };
    (status, mime, content_length, headers)
}

impl Handler {
    fn new(mtm: MainThreadMarker, shared: Rc<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(shared);
        unsafe { msg_send![super(this), init] }
    }

    fn park(&self, dialog: Dialog, reply: Reply) {
        // A dialog nobody answered yet is dismissed before the next replaces it.
        if let Some((_, old)) = self.ivars().dialog.borrow_mut().replace((dialog, reply)) {
            answer(old, false, None);
        }
    }
}

fn answer(reply: Reply, accept: bool, text: Option<&str>) {
    match reply {
        Reply::Alert(b) => b.call(()),
        Reply::Confirm(b) => b.call((Bool::new(accept),)),
        Reply::Prompt(b) => {
            if accept {
                let s = NSString::from_str(text.unwrap_or(""));
                b.call((Retained::as_ptr(&s) as *mut NSString,));
            } else {
                b.call((std::ptr::null_mut(),));
            }
        }
    }
}

/// How native input reaches the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputRoute {
    /// Straight to the web view's responder methods.
    View,
    /// Through `-[NSWindow sendEvent:]`, hit-tested like a real click.
    Window,
}

pub struct WebView {
    view: Retained<GuardedWebView>,
    handler: Retained<Handler>,
    shared: Rc<Shared>,
    mtm: MainThreadMarker,
    pub input_route: InputRoute,
    /// Whether `_setResourceLoadDelegate:` exists on this WebKit.
    pub network_supported: bool,
}

impl WebView {
    /// Creates the web view as a subview of `parent`.
    ///
    /// # Safety
    /// `parent` must be a live `NSView*`, and this must run on the main thread.
    pub unsafe fn new(parent: NonNull<c_void>, frame: Rect) -> Result<Self> {
        unsafe { Self::with_jar(parent, frame, None) }
    }

    /// Like [`Self::new`], with cookies and storage kept in a named jar
    /// (Electron's `persist:codiby-browser-<jar>` partitions). `None` or
    /// `"default"` uses WebKit's default store.
    ///
    /// # Safety
    /// Same as [`Self::new`].
    pub unsafe fn with_jar(parent: NonNull<c_void>, frame: Rect, jar: Option<&str>) -> Result<Self> {
        let mtm = MainThreadMarker::new().ok_or_else(|| Error("WebView must be created on the main thread".into()))?;
        let parent: &NSView = unsafe { parent.cast::<NSView>().as_ref() };
        let shared = Rc::new(Shared::default());
        let handler = Handler::new(mtm, shared.clone());
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        // Present as modern macOS Safari so sites like Google serve their modern
        // layout and dark mode instead of legacy fallback HTML.
        unsafe { config.setApplicationNameForUserAgent(Some(ns_string!("Version/18.3 Safari/605.1.15"))) };
        if let Some(jar) = jar.filter(|j| !j.is_empty() && *j != "default") {
            let uuid = NSUUID::initWithUUIDString(NSUUID::alloc(), &NSString::from_str(&jar_uuid(jar)))
                .ok_or_else(|| Error("bad jar id".into()))?;
            let store = unsafe { objc2_web_kit::WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm) };
            unsafe { config.setWebsiteDataStore(&store) };
        }
        let ucc = unsafe { config.userContentController() };
        let script = unsafe {
            WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                WKUserScript::alloc(mtm),
                &NSString::from_str(INJECT_JS),
                WKUserScriptInjectionTime::AtDocumentStart,
                false,
            )
        };
        unsafe {
            ucc.addUserScript(&script);
            ucc.addScriptMessageHandler_name(ProtocolObject::from_ref(&*handler), ns_string!("cb"));
        }
        let view = GuardedWebView::new(mtm, to_ns_rect(parent, frame), &config);
        unsafe {
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*handler)));
            view.setInspectable(true);
        }
        let network_supported = view.respondsToSelector(sel!(_setResourceLoadDelegate:));
        if network_supported {
            let _: () = unsafe { msg_send![&*view, _setResourceLoadDelegate: &*handler] };
        }
        parent.addSubview(&view);
        Ok(Self { view, handler, shared, mtm, input_route: InputRoute::View, network_supported })
    }

    /// [`WebView::new`] as a future, for parity with the Windows backend
    /// (where startup is asynchronous). Ready at once here.
    ///
    /// # Safety
    /// As for [`WebView::new`].
    pub unsafe fn create_async(parent: NonNull<c_void>, frame: Rect) -> impl Future<Output = Result<Self>> + 'static {
        std::future::ready(unsafe { Self::new(parent, frame) })
    }

    /// Resolves when the view can take calls: at once on macOS.
    pub fn ready(&self) -> impl Future<Output = Result<()>> + 'static {
        std::future::ready(Ok(()))
    }

    pub fn set_frame(&self, frame: Rect) {
        if let Some(parent) = unsafe { self.view.superview() } {
            self.view.setFrame(to_ns_rect(&parent, frame));
        }
    }

    /// Moves the view under another parent `NSView`, in this window or
    /// another, at `frame` in the new parent. It is the same `WKWebView`
    /// throughout (this side holds the only strong reference while it is
    /// detached), so the page, its history, cookies, the console / network
    /// buffers and a dialog left open all carry over; nothing reloads.
    /// Keyboard focus follows when the view had it and is shown.
    ///
    /// # Safety
    /// `parent` must be a live `NSView*`, and this must run on the main thread.
    pub unsafe fn reparent(&self, parent: NonNull<c_void>, frame: Rect) -> Result<()> {
        let parent: &NSView = unsafe { parent.cast::<NSView>().as_ref() };
        let current = unsafe { self.view.superview() };
        if current.as_deref().is_some_and(|c| std::ptr::eq(c, parent)) {
            self.view.setFrame(to_ns_rect(parent, frame));
            return Ok(());
        }
        let had_focus = self.has_focus();
        // The window it leaves gives keyboard input back to the host view.
        self.give_back_focus();
        self.view.removeFromSuperview();
        self.view.setFrame(to_ns_rect(parent, frame));
        parent.addSubview(&self.view);
        if had_focus && !self.view.isHidden() {
            self.take_focus();
        }
        Ok(())
    }

    /// The `WKWebView` itself, for a host that composites it (GPUI's
    /// `NativeView`). The host must take it out of no other hierarchy than
    /// one [`Self::detach_from_superview`] already left.
    pub fn ns_view(&self) -> NonNull<c_void> {
        NonNull::new(Retained::as_ptr(&self.view) as *mut c_void).expect("a retained view is never null")
    }

    /// Takes the view out of the view it sits in (handing keyboard input
    /// back first) and shows it, so a compositing host can adopt it. The page
    /// and every buffer stay: this side keeps the only strong reference.
    pub fn detach_from_superview(&self) {
        self.give_back_focus();
        self.view.removeFromSuperview();
        self.view.setHidden(false);
    }

    /// The `NSView*` the view sits in, if any.
    pub fn parent(&self) -> Option<NonNull<c_void>> {
        let sv = unsafe { self.view.superview() }?;
        NonNull::new(Retained::as_ptr(&sv) as *mut c_void)
    }

    /// Whether the view (or something inside it) is its window's first responder.
    fn has_focus(&self) -> bool {
        view_has_focus(&self.view)
    }

    /// Stops the view painting its own white canvas, so a page with a
    /// transparent background shows the window behind it.
    pub fn set_transparent(&self) {
        let no = objc2_foundation::NSNumber::new_bool(false);
        let _: () = unsafe { msg_send![&*self.view, setValue: &*no, forKey: ns_string!("drawsBackground")] };
    }

    pub fn set_visible(&self, visible: bool) {
        if !visible {
            // A hidden view can't be typed into: the host gets the keys back.
            self.give_back_focus();
        }
        self.view.setHidden(!visible);
    }

    /// If the view has keyboard input, hands it to the view it sits in (the
    /// host's own view).
    fn give_back_focus(&self) {
        self.view.ivars().restore_to.borrow_mut().take();
        if !self.has_focus() {
            return;
        }
        if let (Some(w), Some(parent)) = (self.view.window(), unsafe { self.view.superview() }) {
            w.makeFirstResponder(Some(&parent));
        }
    }

    /// Whether the view is on screen: in a window, with neither it nor a
    /// view it sits in hidden (a compositing host hides its container).
    pub fn is_visible(&self) -> bool {
        self.view.window().is_some() && !self.view.isHiddenOrHasHiddenAncestor()
    }

    /// Rounds the view's corners (its layer clips the page), so it can sit
    /// inside a rounded card. Cheap to repeat: a no-op once set.
    pub fn set_corner_radius(&self, radius: f64) {
        unsafe {
            let layer: *mut AnyObject = msg_send![&*self.view, layer];
            if layer.is_null() {
                let _: () = msg_send![&*self.view, setWantsLayer: true];
            }
            let layer: *mut AnyObject = msg_send![&*self.view, layer];
            if layer.is_null() {
                return;
            }
            let current: f64 = msg_send![layer, cornerRadius];
            if (current - radius).abs() > f64::EPSILON {
                let _: () = msg_send![layer, setCornerRadius: radius];
                let _: () = msg_send![layer, setMasksToBounds: true];
            }
        }
    }

    pub fn navigate(&self, url: &str) -> Result<()> {
        let u = NSURL::URLWithString(&NSString::from_str(url)).ok_or_else(|| Error(format!("bad url: {url}")))?;
        let req = NSURLRequest::requestWithURL(&u);
        unsafe { self.view.loadRequest(&req) };
        Ok(())
    }

    /// Loads an HTML document directly into the web view (used by mockup previews).
    pub fn load_html(&self, html: &str) -> Result<()> {
        let content = NSString::from_str(html);
        unsafe { self.view.loadHTMLString_baseURL(&content, None) };
        Ok(())
    }

    pub fn url(&self) -> Option<String> {
        unsafe { self.view.URL() }.and_then(|u| ns(u.absoluteString()))
    }

    pub fn title(&self) -> Option<String> {
        ns(unsafe { self.view.title() })
    }

    pub fn is_loading(&self) -> bool {
        unsafe { self.view.isLoading() }
    }

    pub fn go_back(&self) {
        unsafe { self.view.goBack() };
    }

    pub fn go_forward(&self) {
        unsafe { self.view.goForward() };
    }

    pub fn can_go_back(&self) -> bool {
        unsafe { self.view.canGoBack() }
    }

    pub fn can_go_forward(&self) -> bool {
        unsafe { self.view.canGoForward() }
    }

    pub fn reload(&self) {
        unsafe { self.view.reload() };
    }

    /// Runs `body` as the body of an async function in the page and returns
    /// what it returns, through JSON.
    pub fn evaluate(&self, body: &str) -> impl Future<Output = Result<Value>> + 'static {
        let (tx, rx) = oneshot::channel::<Result<Value>>();
        let tx = RefCell::new(Some(tx));
        let js = format!("return JSON.stringify((await (async () => {{\n{body}\n}})()) ?? null);");
        let block = RcBlock::new(move |res: *mut AnyObject, err: *mut NSError| {
            let out = if let Some(err) = unsafe { err.as_ref() } {
                Err(Error(js_error(err)))
            } else if let Some(obj) = unsafe { res.as_ref() } {
                match obj.downcast_ref::<NSString>() {
                    Some(s) => serde_json::from_str(&s.to_string()).map_err(|e| Error(e.to_string())),
                    None => Ok(Value::Null),
                }
            } else {
                Ok(Value::Null)
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(out);
            }
        });
        unsafe {
            self.view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(&js),
                None,
                None,
                &WKContentWorld::pageWorld(self.mtm),
                Some(&block),
            );
        }
        async move { rx.await.unwrap_or_else(|_| Err(Error("evaluation dropped".into()))) }
    }

    /// The page as an ARIA tree, each actionable node tagged `[ref=eN]`.
    pub fn snapshot(&self) -> impl Future<Output = Result<String>> + 'static {
        let f = self.evaluate("return window.__cb.snapshot();");
        async move { Ok(f.await?.as_str().unwrap_or_default().to_owned()) }
    }

    /// Clicks the element behind `r` with a native mouse down/up pair.
    pub async fn click(&self, r: &str) -> Result<()> {
        self.click_with(r, MouseButton::Left, false).await
    }

    /// Clicks with any button; `double` sends a second down/up with click count 2.
    pub async fn click_with(&self, r: &str, button: MouseButton, double: bool) -> Result<()> {
        let (x, y) = self.point_of(r).await?;
        self.click_at_with(x, y, button, double)
    }

    /// Moves the pointer over the element behind `r`.
    pub async fn hover(&self, r: &str) -> Result<()> {
        let (x, y) = self.point_of(r).await?;
        let ev = self.mouse_event(NSEventType::MouseMoved, x, y, 0)?;
        self.deliver(&ev);
        Ok(())
    }

    /// Focuses the element behind `r` without clicking it.
    pub async fn focus(&self, r: &str) -> Result<()> {
        self.evaluate(&format!("window.__cb.el({}).focus(); return true;", Value::from(r))).await.map(|_| ())
    }

    async fn point_of(&self, r: &str) -> Result<(f64, f64)> {
        let p = self.evaluate(&format!("return window.__cb.point({});", Value::from(r))).await?;
        Ok((p["x"].as_f64().unwrap_or(0.), p["y"].as_f64().unwrap_or(0.)))
    }

    /// Clicks at `(x, y)` in the page's viewport (CSS px = points at zoom 1).
    pub fn click_at(&self, x: f64, y: f64) -> Result<()> {
        self.click_at_with(x, y, MouseButton::Left, false)
    }

    pub fn click_at_with(&self, x: f64, y: f64, button: MouseButton, double: bool) -> Result<()> {
        let (down, up) = match button {
            MouseButton::Left => (NSEventType::LeftMouseDown, NSEventType::LeftMouseUp),
            MouseButton::Right => (NSEventType::RightMouseDown, NSEventType::RightMouseUp),
            MouseButton::Middle => (NSEventType::OtherMouseDown, NSEventType::OtherMouseUp),
        };
        let moved = self.mouse_event(NSEventType::MouseMoved, x, y, 0)?;
        self.deliver(&moved);
        self.driven(|| {
            for count in if double { 1..=2 } else { 1..=1 } {
                let d = self.mouse_event(down, x, y, count)?;
                self.deliver(&d);
                let u = self.mouse_event(up, x, y, count)?;
                self.deliver(&u);
            }
            Ok(())
        })
    }

    /// Types `text` into the focused element, one native key event per character.
    pub fn type_text(&self, text: &str) -> Result<()> {
        self.driven(|| {
            for ch in text.chars() {
                let s = ch.to_string();
                self.key(&s, 0)?;
            }
            Ok(())
        })
    }

    /// Presses a named key (see [`crate::KEYS`]) or a single character.
    pub fn press_key(&self, name: &str) -> Result<()> {
        self.press_key_with(name, Modifiers::default())
    }

    /// Presses a key with modifiers held, e.g. from [`crate::parse_key_combo`].
    pub fn press_key_with(&self, name: &str, mods: Modifiers) -> Result<()> {
        let (chars, code): (&str, u16) = match name {
            "Enter" => ("\r", 36),
            "Tab" => ("\t", 48),
            "Backspace" => ("\u{7f}", 51),
            "Delete" => ("\u{f728}", 117),
            "Escape" => ("\u{1b}", 53),
            "ArrowLeft" => ("\u{f702}", 123),
            "ArrowRight" => ("\u{f703}", 124),
            "ArrowDown" => ("\u{f701}", 125),
            "ArrowUp" => ("\u{f700}", 126),
            "Home" => ("\u{f729}", 115),
            "End" => ("\u{f72b}", 119),
            "PageUp" => ("\u{f72c}", 116),
            "PageDown" => ("\u{f72d}", 121),
            "Space" => (" ", 49),
            other if other.chars().count() == 1 => (other, 0),
            other => return Err(Error(format!("unknown key: {other}"))),
        };
        let mut flags = NSEventModifierFlags::empty();
        if mods.control { flags |= NSEventModifierFlags::Control; }
        if mods.alt { flags |= NSEventModifierFlags::Option; }
        if mods.shift { flags |= NSEventModifierFlags::Shift; }
        if mods.meta { flags |= NSEventModifierFlags::Command; }
        self.driven(|| self.key_with(chars, code, flags))
    }

    pub fn console_messages(&self) -> Vec<ConsoleMessage> {
        self.shared.console.borrow().clone()
    }

    pub fn network_requests(&self) -> Vec<NetworkRequest> {
        self.shared.network.borrow().clone()
    }

    pub fn clear_network_requests(&self) {
        self.shared.network.borrow_mut().clear();
    }

    /// Cheap change-detection fingerprint `(total, finished_count)` for UI polling.
    pub fn network_fingerprint(&self) -> (usize, usize) {
        let net = self.shared.network.borrow();
        let finished = net.iter().filter(|r| r.finished).count();
        (net.len(), finished)
    }

    pub fn pending_dialog(&self) -> Option<Dialog> {
        self.shared.dialog.borrow().as_ref().map(|(d, _)| d.clone())
    }

    /// Accepts or dismisses the open dialog; `text` answers a prompt.
    pub fn handle_dialog(&self, accept: bool, text: Option<&str>) -> Result<Dialog> {
        let (d, reply) = self.shared.dialog.borrow_mut().take().ok_or_else(|| Error("no dialog is open".into()))?;
        answer(reply, accept, text);
        Ok(d)
    }

    /// PNG of the visible page.
    pub fn screenshot(&self) -> impl Future<Output = Result<Vec<u8>>> + 'static {
        let (tx, rx) = oneshot::channel::<Result<Vec<u8>>>();
        let tx = RefCell::new(Some(tx));
        let block = RcBlock::new(move |img: *mut NSImage, err: *mut NSError| {
            let out = match (unsafe { img.as_ref() }, unsafe { err.as_ref() }) {
                (Some(img), _) => png_of(img),
                (None, Some(e)) => Err(Error(e.localizedDescription().to_string())),
                _ => Err(Error("no image".into())),
            };
            if let Some(tx) = tx.borrow_mut().take() {
                let _ = tx.send(out);
            }
        });
        unsafe { self.view.takeSnapshotWithConfiguration_completionHandler(None, &block) };
        async move { rx.await.unwrap_or_else(|_| Err(Error("snapshot dropped".into()))) }
    }

    // ── Native input ───────────────────────────────────────────────────────

    /// The content `NSView` of the window the view is in.
    pub fn window_view(&self) -> Option<NonNull<c_void>> {
        let cv = self.view.window()?.contentView()?;
        NonNull::new(Retained::as_ptr(&cv) as *mut c_void)
    }

    /// `(x, y)` of the page (CSS px) in the window's coordinates, bottom-left origin.
    pub fn window_point_of(&self, x: f64, y: f64) -> (f64, f64) {
        let p = self.window_point(x, y);
        (p.x, p.y)
    }

    fn window_point(&self, x: f64, y: f64) -> CGPoint {
        let local = if self.view.isFlipped() {
            CGPoint::new(x, y)
        } else {
            CGPoint::new(x, self.view.bounds().size.height - y)
        };
        self.view.convertPoint_toView(local, None)
    }

    fn mouse_event(&self, kind: NSEventType, x: f64, y: f64, clicks: isize) -> Result<Retained<NSEvent>> {
        let window = self.view.window().ok_or_else(|| Error("web view is not in a window".into()))?;
        let loc = self.window_point(x, y);
        let pressure = if matches!(kind, NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown) { 1.0 } else { 0.0 };
        unsafe {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                loc,
                NSEventModifierFlags::empty(),
                NSProcessInfo::processInfo().systemUptime(),
                window.windowNumber(),
                None,
                0,
                clicks,
                pressure,
            )
        }
        .ok_or_else(|| Error("could not build mouse event".into()))
    }

    fn key(&self, chars: &str, code: u16) -> Result<()> {
        self.key_with(chars, code, NSEventModifierFlags::empty())
    }

    fn key_with(&self, chars: &str, code: u16, flags: NSEventModifierFlags) -> Result<()> {
        // Command shortcuts (⌘A, ⌘C…) go through the menu / key equivalents.
        if flags.contains(NSEventModifierFlags::Command) {
            let window = self.view.window().ok_or_else(|| Error("web view is not in a window".into()))?;
            let s = NSString::from_str(chars);
            let ev = unsafe {
                NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    NSEventType::KeyDown, CGPoint::ZERO, flags, NSProcessInfo::processInfo().systemUptime(),
                    window.windowNumber(), None, &s, &s, false, code,
                )
            }
            .ok_or_else(|| Error("could not build key event".into()))?;
            if !self.view.performKeyEquivalent(&ev) {
                self.deliver(&ev);
            }
            return Ok(());
        }
        let window = self.view.window().ok_or_else(|| Error("web view is not in a window".into()))?;
        let s = NSString::from_str(chars);
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            let ev = unsafe {
                NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    kind,
                    CGPoint::ZERO,
                    flags,
                    NSProcessInfo::processInfo().systemUptime(),
                    window.windowNumber(),
                    None,
                    &s,
                    &s,
                    false,
                    code,
                )
            }
            .ok_or_else(|| Error("could not build key event".into()))?;
            self.deliver(&ev);
        }
        Ok(())
    }

    /// Makes the view first responder (it accepts while this runs).
    fn take_focus(&self) {
        if let Some(w) = self.view.window() {
            self.view.ivars().allow.set(true);
            w.makeFirstResponder(Some(&self.view));
            self.view.ivars().allow.set(false);
        }
    }

    /// Runs synthetic input with the view holding keyboard input, then gives
    /// it back to whoever had it, unless that was this view already (a person
    /// who clicked into the page keeps typing there).
    fn driven<R>(&self, f: impl FnOnce() -> Result<R>) -> Result<R> {
        let state = self.view.ivars();
        if !self.has_focus() {
            if let Some(w) = self.view.window() {
                let previous = w.firstResponder();
                self.take_focus();
                if self.has_focus() {
                    *state.restore_to.borrow_mut() = previous;
                }
            }
        }
        state.allow.set(true);
        let out = f();
        state.allow.set(false);
        if state.restore_to.borrow().is_some() {
            self.view.restore_focus_soon();
        }
        out
    }

    fn deliver(&self, ev: &NSEvent) {
        match self.input_route {
            InputRoute::Window => {
                if let Some(w) = self.view.window() {
                    w.sendEvent(ev);
                }
            }
            InputRoute::View => unsafe {
                match ev.r#type() {
                    NSEventType::LeftMouseDown => self.view.mouseDown(ev),
                    NSEventType::LeftMouseUp => self.view.mouseUp(ev),
                    NSEventType::RightMouseDown => self.view.rightMouseDown(ev),
                    NSEventType::RightMouseUp => self.view.rightMouseUp(ev),
                    NSEventType::OtherMouseDown => self.view.otherMouseDown(ev),
                    NSEventType::OtherMouseUp => self.view.otherMouseUp(ev),
                    NSEventType::MouseMoved => self.view.mouseMoved(ev),
                    NSEventType::KeyDown => self.view.keyDown(ev),
                    NSEventType::KeyUp => self.view.keyUp(ev),
                    _ => {}
                }
            },
        }
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        unsafe {
            if let Some((_, reply)) = self.shared.dialog.borrow_mut().take() {
                answer(reply, false, None);
            }
            self.view.configuration().userContentController().removeScriptMessageHandlerForName(ns_string!("cb"));
            self.view.setUIDelegate(None);
            if self.network_supported {
                let nil: *const AnyObject = std::ptr::null();
                let _: () = msg_send![&*self.view, _setResourceLoadDelegate: nil];
            }
            self.give_back_focus();
            self.view.removeFromSuperview();
        }
        let _ = &self.handler;
    }
}

/// A stable UUID per jar name (FNV-1a over the name, laid out as a v4-shaped UUID).
fn jar_uuid(jar: &str) -> String {
    let mut h: [u64; 2] = [0xcbf29ce484222325, 0x84222325cbf29ce4];
    for (i, b) in jar.bytes().enumerate() {
        let k = i % 2;
        h[k] ^= b as u64;
        h[k] = h[k].wrapping_mul(0x100000001b3);
    }
    let b: Vec<u8> = h[0].to_be_bytes().into_iter().chain(h[1].to_be_bytes()).collect();
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-4{:01x}{:02x}-a{:01x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6] & 0xf, b[7], b[8] & 0xf, b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn to_ns_rect(parent: &NSView, r: Rect) -> CGRect {
    let y = if parent.isFlipped() { r.y } else { parent.bounds().size.height - r.y - r.height };
    CGRect::new(CGPoint::new(r.x, y), CGSize::new(r.width.max(0.), r.height.max(0.)))
}

/// WebKit reports script errors with a generic description; the message is
/// in `userInfo["WKJavaScriptExceptionMessage"]`.
fn js_error(err: &NSError) -> String {
    let info = err.userInfo();
    let msg = info
        .objectForKey(ns_string!("WKJavaScriptExceptionMessage"))
        .and_then(|v| v.downcast::<NSString>().ok())
        .map(|s| s.to_string());
    msg.unwrap_or_else(|| err.localizedDescription().to_string())
}

fn png_of(img: &NSImage) -> Result<Vec<u8>> {
    let tiff = img.TIFFRepresentation().ok_or_else(|| Error("no TIFF data".into()))?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff).ok_or_else(|| Error("no bitmap".into()))?;
    let props = NSDictionary::new();
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }
        .ok_or_else(|| Error("PNG encoding failed".into()))?;
    Ok(png.to_vec())
}

/// Gives keyboard input to `host` (a window's own content view) if a web
/// view, or the window itself, has it. Hosts call this on a press in their
/// own content: AppKit doesn't move first responder for a view that doesn't
/// accept it on click, so a web view clicked earlier would keep the keys.
///
/// # Safety
/// `host` must be a live `NSView*`, and this must run on the main thread.
pub unsafe fn focus_host(host: NonNull<c_void>) {
    let host: &NSView = unsafe { host.cast::<NSView>().as_ref() };
    let Some(w) = host.window() else { return };
    let is_host = w.firstResponder().is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r).cast::<c_void>(), (host as *const NSView).cast()));
    if !is_host {
        w.makeFirstResponder(Some(host));
    }
}
