//! Markdown for chat messages, after `components/Markdown.tsx`: GFM parsed
//! with markdown-rs, typeset with the web's classes, plus the Codiby fenced
//! figures (```diffdoc, ```explain, ```ui) routed out by [`fences`].

mod autolink;
mod blocks;
mod colors;
pub(crate) use colors::{violet_300, violet_400};
pub(crate) mod detect;
pub(crate) mod diff_doc;
mod diff_doc_view;
pub(crate) mod explain;
mod explain_view;
mod fences;
pub(crate) mod highlight;
#[cfg(target_os = "macos")]
mod html_frame;
mod inline;
mod memo;
pub(crate) mod state;
mod text;
pub(crate) mod ui_block;
mod ui_block_view;

#[cfg(feature = "snapshot")]
pub(crate) mod fixture;

#[cfg(target_os = "macos")]
pub(crate) use html_frame::begin_frame;
#[cfg(all(target_os = "macos", feature = "snapshot"))]
pub(crate) use html_frame::visible as visible_html_frames;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::*;

pub(crate) use explain::ExplainParts;
use fences::{Segment, split_block_segments};

/// What the figures in a message can ask the app to do.
pub(crate) struct Actions {
    /// Send `text` as the user's next message in this session.
    pub send: Box<dyn Fn(String, &mut Window, &mut App)>,
    pub open_file: Box<dyn Fn(String, Option<u32>, &mut Window, &mut App)>,
    pub open_session: Box<dyn Fn(String, &mut Window, &mut App)>,
    /// A session's current name, for `codiby-session:` chips.
    pub session_name: Box<dyn Fn(&str) -> Option<String>>,
    /// Opens the picture viewer on the thread picture with this key.
    pub open_image: Rc<dyn Fn(String, &mut Window, &mut App)>,
    /// Opens an HTML mockup in the embedded preview panel (without URL bar).
    pub open_mockup: Rc<dyn Fn(String, String, &mut Window, &mut App)>,
}

/// Everything a message's markdown needs from outside its own text.
#[derive(Clone)]
pub(crate) struct MdCtx {
    /// Anchors `explain` and `ui` blocks to the message that authored them.
    pub message_id: SharedString,
    pub actions: Option<Rc<Actions>>,
    pub explain: Rc<ExplainParts>,
    /// Text that changes on every frame (a reply still streaming): parsed
    /// fresh each time instead of filling the caches with every prefix.
    pub transient: bool,
}

impl MdCtx {
    #[cfg(test)]
    pub fn new(message_id: impl Into<SharedString>) -> Self {
        Self { message_id: message_id.into(), actions: None, explain: Rc::default(), transient: false }
    }
}

/// Element ids, unique within a message and stable while its text is.
pub(crate) struct Ids {
    prefix: SharedString,
    n: Cell<u64>,
}

impl Ids {
    fn new(prefix: SharedString) -> Self {
        Self { prefix, n: Cell::new(0) }
    }
    pub fn next(&self) -> ElementId {
        let n = self.n.get();
        self.n.set(n + 1);
        ElementId::Name(format!("md-{}-{n}", self.prefix).into())
    }
    /// A key for state that must survive remounts, e.g. a stepper position.
    pub fn key(&self, what: &str) -> String {
        format!("{}:{what}", self.prefix)
    }
    pub fn order(&self) -> u64 {
        self.n.get()
    }
}

const BLOCK_LANGS: &[&str] = &["diffdoc", "explain", "ui"];

/// The rendered body of one message.
pub(crate) fn render(text: &str, ctx: &MdCtx, window: &mut Window, cx: &mut App) -> AnyElement {
    let ids = Ids::new(ctx.message_id.clone());
    let segments = if ctx.transient {
        Rc::new(split_block_segments(text, BLOCK_LANGS))
    } else {
        memo::memo("segments", text, |t| split_block_segments(t, BLOCK_LANGS))
    };
    let mut col = div().w_full().min_w_0().flex().flex_col();
    let (mut explain_n, mut ui_n) = (0, 0);
    for seg in segments.iter() {
        col = match seg {
            Segment::Md(t) => col.child(blocks::render_doc(t, ctx, &ids, window, cx)),
            Segment::Block { lang, source } => match lang.as_str() {
                "diffdoc" => col.child(diff_doc_view::render(source, ctx, &ids)),
                "ui" => {
                    let block_id = format!("{}:{ui_n}", ctx.message_id);
                    ui_n += 1;
                    col.child(ui_block_view::render(source, &block_id, ctx, &ids, window, cx))
                }
                _ => {
                    let block_id = explain::explain_block_id(&ctx.message_id, explain_n);
                    explain_n += 1;
                    col.child(explain_view::render(source, &block_id, ctx, &ids))
                }
            },
            Segment::Pending { lang } => col.child(match lang.as_str() {
                "ui" => ui_block_view::pending(),
                "explain" => explain_view::pending(),
                _ => diff_doc_view::pending(),
            }),
        };
    }
    col.into_any_element()
}

/// What every message of one thread shares: the app actions, the explain
/// state derived from the transcript, and the messages that state hides.
#[derive(Clone, Default)]
pub(crate) struct ThreadEnv {
    pub actions: Option<Rc<Actions>>,
    pub explain: Rc<ExplainParts>,
    pub hidden: Rc<HashSet<String>>,
    /// Tool call id → index of its latest result in the messages.
    pub results: Rc<std::collections::HashMap<String, usize>>,
}

impl ThreadEnv {
    pub fn new(messages: &[crate::api::ChatMessage], actions: Option<Rc<Actions>>) -> Self {
        let (parts, mut hidden) = explain::collect_explain_parts(messages.iter().map(|m| explain::SourceMessage {
            id: &m.id,
            role: &m.role,
            content: m.content.as_str().unwrap_or(""),
            is_thinking: m.is_thinking,
        }));
        let mut results = std::collections::HashMap::new();
        for (i, m) in messages.iter().enumerate() {
            if let (true, Some(id)) = (m.is_tool_result, m.tool_use_id.as_ref()) {
                results.insert(id.clone(), i);
            }
        }
        hidden.extend(crate::chat_state::repeated_results(messages));
        Self { actions, explain: Rc::new(parts), hidden: Rc::new(hidden), results: Rc::new(results) }
    }

    /// The result of tool call `id`, out of the `messages` this was built from.
    pub fn result_of<'a>(&self, id: &str, messages: &'a [crate::api::ChatMessage]) -> Option<&'a crate::api::ChatMessage> {
        self.results.get(id).and_then(|i| messages.get(*i))
    }

    pub fn ctx(&self, message_id: impl Into<SharedString>) -> MdCtx {
        MdCtx { message_id: message_id.into(), actions: self.actions.clone(), explain: self.explain.clone(), transient: false }
    }

    /// For the reply being streamed in.
    pub fn streaming_ctx(&self, message_id: impl Into<SharedString>) -> MdCtx {
        MdCtx { transient: true, ..self.ctx(message_id) }
    }
}

/// Copies `text` and flashes `key` as copied for 1.5 s.
pub(crate) fn copy_with_flash(text: String, key: String, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    state::set(&key, Some(std::time::Instant::now()));
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(1550)).await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

pub(crate) fn flashed(key: &str) -> bool {
    state::get::<Option<std::time::Instant>>(key).is_some_and(|t| t.elapsed().as_millis() < 1500)
}

fn css_hex(c: Rgba) -> String {
    let b = |v: f32| (v * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// The document a `cx-html` block runs in: the agent's markup on a
/// transparent page that inherits the app's tokens as CSS variables
/// (`THEME_VARS` in UiBlock.tsx).
pub(crate) fn html_frame_doc(html: &str) -> String {
    use crate::theme;
    let vars = [
        ("--bg", theme::base()),
        ("--surface", theme::surface()),
        ("--surface-2", theme::surface_light()),
        ("--surface-3", theme::surface_lighter()),
        ("--border", theme::border()),
        ("--border-2", theme::border_light()),
        ("--text", theme::zinc_200()),
        ("--text-2", theme::zinc_400()),
        ("--muted", theme::zinc_500()),
        ("--accent", colors::violet_400()),
        ("--red", theme::red_400()),
        ("--amber", theme::amber_400()),
        ("--green", theme::green_400()),
        ("--blue", theme::blue_400_v4()),
    ]
    .iter()
    .map(|(k, v)| format!("{k}:{}", css_hex(*v)))
    .collect::<Vec<_>>()
    .join(";");
    let scheme = if theme::is_light() { "light" } else { "dark" };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>:root{{{vars};--font:Geist,ui-sans-serif,system-ui,sans-serif;--mono:'Geist Mono',ui-monospace,Menlo,monospace;color-scheme:{scheme}}}\nhtml,body{{margin:0;background:transparent;color:var(--text);font:12px/1.6 var(--font);overflow:hidden}}\ncode{{font-family:var(--mono)}}</style></head><body>{html}</body></html>"
    )
}
