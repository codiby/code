//! Chat thread (`ChatThread.tsx` / `MessageBubble.tsx`).

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::text::TextViewStyle;
use serde_json::Value;
use std::rc::Rc;

use crate::api::ChatMessage;
use crate::markdown::{self, Actions, MdCtx, ThreadEnv};
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

/// One entry of the virtualized thread.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Row {
    /// The thread's top padding.
    Top,
    /// Load-older-history banner/button when the bridge holds earlier pages.
    Older,
    /// `messages[i]`.
    Msg(usize),
    /// A collapsed/expandable run of consecutive collapsible tool calls (and
    /// any interleaved thoughts), matching Electron's `ToolRunBubble`/`ToolSteps`.
    ToolRun { indices: Rc<[usize]>, is_tail: bool },
    Perm,
    Thinking,
    Partial,
    Working,
    /// `queued[i]`: a message waiting for the running turn.
    Queued(usize),
    Loading,
    /// The thread's bottom padding.
    Bottom,
}

/// Tools whose card carries direct user interaction and must never be folded
/// into a one-line tool run summary (`NEVER_COLLAPSE` in `tool-runs.ts`).
const NEVER_COLLAPSE_TOOLS: &[&str] = &[
    "Agent",
    "AskUserQuestion",
    "ExitPlanMode",
    "EnterPlanMode",
    "TodoWrite",
    "TaskCreate",
    "TaskUpdate",
    "TaskGet",
    "TaskList",
];

fn is_collapsible_tool(m: &ChatMessage) -> bool {
    if m.is_tool_result {
        return false;
    }
    let Some(name) = m.tool_name.as_deref() else {
        return false;
    };
    !NEVER_COLLAPSE_TOOLS.contains(&name) && !name.ends_with("mockup_write")
}

/// Groups contiguous collapsible tool calls (plus any interleaved thinking)
/// into `Row::ToolRun` entries while leaving regular user/assistant messages
/// completely ungrouped.
fn fold_tool_runs(messages: &[ChatMessage], visible: &[usize], streaming: bool, has_partial_text: bool) -> Vec<Row> {
    let mut out = Vec::with_capacity(visible.len());
    let mut i = 0;
    while i < visible.len() {
        let m = &messages[visible[i]];
        if is_collapsible_tool(m) || m.is_thinking {
            let mut j = i;
            let mut tools = 0usize;
            while j < visible.len() {
                let cur = &messages[visible[j]];
                if is_collapsible_tool(cur) {
                    tools += 1;
                    j += 1;
                } else if cur.is_thinking {
                    j += 1;
                } else {
                    break;
                }
            }
            let is_tail = j == visible.len();
            let live_tail = is_tail && streaming && !has_partial_text;
            // Fold when 2+ items (with at least 1 tool) OR a single live tool at the tail.
            if tools > 0 && (j - i >= 2 || live_tail) {
                let indices: Rc<[usize]> = Rc::from(&visible[i..j]);
                out.push(Row::ToolRun { indices, is_tail });
                i = j;
                continue;
            }
        }
        out.push(Row::Msg(visible[i]));
        i += 1;
    }
    out
}

/// Shortens `mcp__server__action_name` → `action name` (`shortToolName` in `tool-runs.ts`).
fn short_tool_name(name: &str) -> String {
    let action = if name.starts_with("mcp__") {
        name.rsplit("__").next().unwrap_or(name)
    } else {
        name
    };
    action.replace('_', " ")
}

fn path_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(path)
}

/// Strips leading `cd ... &&` and trailing output redirection (`shortCommand` in `tool-steps.ts`).
fn short_command(command: &str) -> String {
    let mut s = command.trim().lines().next().unwrap_or("").trim().to_owned();
    loop {
        let trimmed = s.trim_start();
        if let Some(rest) = trimmed.strip_prefix("cd ") {
            if let Some(pos) = rest.find("&&").or_else(|| rest.find(';')) {
                let skip = if rest[pos..].starts_with("&&") { 2 } else { 1 };
                s = rest[pos + skip..].trim_start().to_owned();
                continue;
            }
        }
        break;
    }
    for suffix in ["2>&1", "2>/dev/null"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim_end().to_owned();
        }
    }
    if s.chars().count() > 80 {
        format!("{}…", s.chars().take(77).collect::<String>())
    } else {
        s
    }
}

/// One-line description of what a tool step is currently doing (`stepLabel` in `ToolSteps.tsx`).
fn tool_step_label(m: &ChatMessage, running: bool) -> String {
    if m.is_thinking {
        return "Thinking…".into();
    }
    let name = m.tool_name.as_deref().unwrap_or("Tool");
    let lower = name.to_ascii_lowercase();
    let input = m.tool_input.as_ref();
    let str_of = |keys: &[&str]| -> Option<&str> {
        let v = input?;
        keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str)).filter(|s| !s.is_empty())
    };
    match lower.as_str() {
        "read" => {
            let verb = if running { "Reading" } else { "Read" };
            match str_of(&["file_path", "filePath", "path"]) {
                Some(p) => format!("{verb} {}", path_basename(p)),
                None => verb.into(),
            }
        }
        "grep" | "glob" => {
            let verb = if running { "Searching" } else { "Searched" };
            match str_of(&["pattern", "query", "path"]) {
                Some(pat) => format!("{verb} \"{pat}\""),
                None => verb.into(),
            }
        }
        "edit" | "multiedit" | "codexedit" => {
            let verb = if running { "Editing" } else { "Edited" };
            match str_of(&["file_path", "filePath", "path"]) {
                Some(p) => format!("{verb} {}", path_basename(p)),
                None => verb.into(),
            }
        }
        "write" => {
            let verb = if running { "Creating" } else { "Created" };
            match str_of(&["file_path", "filePath", "path"]) {
                Some(p) => format!("{verb} {}", path_basename(p)),
                None => verb.into(),
            }
        }
        "bash" => match str_of(&["command", "description"]) {
            Some(cmd) => short_command(cmd),
            None => "Bash".into(),
        },
        _ => {
            let short = short_tool_name(name);
            match str_of(&["description", "query", "url", "pattern", "name", "file_path", "path", "command"]) {
                Some(d) => {
                    let clip = if d.chars().count() > 60 { format!("{}…", d.chars().take(57).collect::<String>()) } else { d.to_owned() };
                    format!("{short} {clip}")
                }
                None => short,
            }
        }
    }
}

/// Find-in-chat bar (`ChatFindWidget.tsx`): ⌘F, live matches across the active
/// thread, Enter / ⌘G next, ⇧Enter / ⇧⌘G previous, Esc closes.
pub(crate) struct ChatFind {
    pub input: Entity<InputState>,
    pub matches: Vec<usize>,
    pub current: usize,
    _sub: Subscription,
}

/// What the list shows for the active chat, rebuilt only when the chat
/// changes: the rows, a key per row to tell which ones changed, and the
/// thread-wide markdown state.
#[derive(Default)]
pub(crate) struct ThreadCache {
    session: String,
    /// (rev, len, buffer address, loaded, streaming, has_partial_text) of the messages it was built from.
    built: Option<(u64, usize, usize, bool, bool, bool)>,
    body: Vec<Row>,
    body_keys: Vec<u64>,
    rows: Vec<Row>,
    keys: Vec<u64>,
    env: ThreadEnv,
}

/// How far past the viewport rows are laid out, so a scroll step lands on
/// rows already measured.
pub(crate) const OVERDRAW: f32 = 1000.;

pub(crate) fn new_chat_list() -> ListState {
    let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
    list.set_follow_mode(FollowMode::Tail);
    list
}

fn content_len(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Null => 0,
        other => other.to_string().len(),
    }
}

fn row_key(m: &ChatMessage, result: Option<&ChatMessage>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.id.hash(&mut h);
    content_len(&m.content).hash(&mut h);
    m.images.len().hash(&mut h);
    m.tool_input.as_ref().map(content_len).hash(&mut h);
    (m.is_error, m.terminal_exited, m.exit_code).hash(&mut h);
    if let Some(r) = result {
        r.id.hash(&mut h);
        content_len(&r.content).hash(&mut h);
        r.is_error.hash(&mut h);
    }
    h.finish()
}

fn queued_key(q: &crate::api::QueuedMessage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("queued", &q.id, q.content.len(), q.images.len()).hash(&mut h);
    h.finish()
}

fn tail_key(row: &Row) -> u64 {
    // Out of the range a hash is likely to hit, one per kind.
    u64::MAX - row_kind(row)
}

fn row_kind(row: &Row) -> u64 {
    match row {
        Row::Top => 0,
        Row::Msg(_) => 1,
        Row::Perm => 2,
        Row::Thinking => 3,
        Row::Partial => 4,
        Row::Working => 5,
        Row::Loading => 6,
        Row::Bottom => 7,
        Row::Queued(_) => 8,
        Row::ToolRun { .. } => 9,
        Row::Older => 10,
    }
}

fn older_key(has_more: bool, loading: bool, remaining: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("older", has_more, loading, remaining).hash(&mut h);
    h.finish()
}

/// Computes minimal back-to-front `(old_range, new_count)` splices transforming
/// `old` into `new`. Anchoring on unchanged unique keys guarantees that two
/// separate changes (e.g. `Row::Older` at index 1 and a new message at the tail,
/// or an async tool result mid-thread plus streaming text) never collapse into
/// one wide splice that wipes cached heights or resets GPUI's `scroll_anchor`.
fn diff_splices(old: &[u64], new: &[u64]) -> Vec<(std::ops::Range<usize>, usize)> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix = old.iter().rev().zip(new.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    if prefix == old_end && prefix == new_end {
        return Vec::new();
    }
    let old_mid = &old[prefix..old_end];
    let new_mid = &new[prefix..new_end];
    if old_mid.is_empty() || new_mid.is_empty() {
        return vec![(prefix..old_end, new_end - prefix)];
    }

    // Patience-style anchor diff on keys appearing once in both slices.
    let mut old_pos: std::collections::HashMap<u64, Option<usize>> = std::collections::HashMap::with_capacity(old_mid.len());
    for (i, &k) in old_mid.iter().enumerate() {
        old_pos.entry(k).and_modify(|v| *v = None).or_insert(Some(i));
    }
    let mut new_counts: std::collections::HashMap<u64, usize> = std::collections::HashMap::with_capacity(new_mid.len());
    for &k in new_mid {
        *new_counts.entry(k).or_insert(0) += 1;
    }
    // Pairs of `(old_idx, new_idx)` ordered by `new_idx`.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (ni, &k) in new_mid.iter().enumerate() {
        if new_counts.get(&k) == Some(&1) {
            if let Some(Some(oi)) = old_pos.get(&k) {
                pairs.push((*oi, ni));
            }
        }
    }
    if pairs.is_empty() {
        return vec![(prefix..old_end, new_end - prefix)];
    }

    // Longest increasing subsequence on `oi` (O(m log m)).
    let mut tails: Vec<usize> = Vec::new(); // indices into `pairs`
    let mut prev: Vec<Option<usize>> = vec![None; pairs.len()];
    for (idx, &(oi, _)) in pairs.iter().enumerate() {
        let pos = tails.partition_point(|&ti| pairs[ti].0 < oi);
        if pos > 0 {
            prev[idx] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(idx);
        } else {
            tails[pos] = idx;
        }
    }
    let mut anchors: Vec<(usize, usize)> = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(idx) = cur {
        anchors.push(pairs[idx]);
        cur = prev[idx];
    }
    anchors.reverse();

    // Emit changed gaps between consecutive anchors, back-to-front.
    let mut ops: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    let mut o_cur = 0usize;
    let mut n_cur = 0usize;
    for (ao, an) in anchors.into_iter().chain(std::iter::once((old_mid.len(), new_mid.len()))) {
        if o_cur < ao || n_cur < an {
            // Trim any non-unique matching prefix/suffix inside this gap too.
            let g_old = &old_mid[o_cur..ao];
            let g_new = &new_mid[n_cur..an];
            let gp = g_old.iter().zip(g_new).take_while(|(a, b)| a == b).count();
            let gm = g_old.len().min(g_new.len()) - gp;
            let gs = g_old.iter().rev().zip(g_new.iter().rev()).take(gm).take_while(|(a, b)| a == b).count();
            let os = prefix + o_cur + gp;
            let oe = prefix + ao - gs;
            let nc = (an - n_cur) - gp - gs;
            if os < oe || nc > 0 {
                ops.push((os..oe, nc));
            }
        }
        o_cur = ao + 1;
        n_cur = an + 1;
    }
    ops.reverse();
    ops
}

fn tool_run_key(indices: &[usize], is_tail: bool, streaming: bool, has_partial: bool, messages: &[ChatMessage], env: &ThreadEnv) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("tool_run", indices.len(), is_tail, is_tail && streaming && !has_partial).hash(&mut h);
    for &i in indices {
        if let Some(m) = messages.get(i) {
            row_key(m, env.result_of(&m.id, messages)).hash(&mut h);
        }
    }
    h.finish()
}

impl CodibyApp {
    pub(crate) fn pane_list(&self, slot: usize) -> &ListState {
        match slot {
            0 => &self.chat_list,
            1 => &self.split_lists[0],
            _ => &self.split_lists[1],
        }
    }

    fn pane_thread(&self, slot: usize) -> &std::cell::RefCell<ThreadCache> {
        match slot {
            0 => &self.thread,
            1 => &self.split_threads[0],
            _ => &self.split_threads[1],
        }
    }

    /// Brings the row list in step with chat `id`, splicing the list where
    /// rows came or went so the others keep their measured heights.
    fn sync_thread(&self, id: &str, cx: &mut Context<Self>) {
        self.sync_thread_slot(0, id, cx);
    }

    fn sync_thread_slot(&self, slot: usize, id: &str, cx: &mut Context<Self>) {
        let chat = self.chats.get(id).filter(|c| c.loaded);
        let built = chat.map(|c| (c.rev, c.messages.len(), c.messages.as_ptr() as usize, c.loaded, c.streaming, !c.partial_text.is_empty()));
        let pane_list = self.pane_list(slot);
        let mut t = self.pane_thread(slot).borrow_mut();
        let switched = t.session != id;
        if switched || t.built != built {
            t.env = match chat {
                Some(c) => ThreadEnv::new(&c.messages, Some(self.markdown_actions(id, cx))),
                None => ThreadEnv::default(),
            };
            t.body.clear();
            t.body_keys.clear();
            if let Some(c) = chat {
                let visible: Vec<usize> = c
                    .messages
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.parent_tool_use_id.is_none() && !m.is_tool_result && !t.env.hidden.contains(&m.id))
                    .map(|(i, _)| i)
                    .collect();
                let has_partial = !c.partial_text.is_empty();
                let folded = fold_tool_runs(&c.messages, &visible, c.streaming, has_partial);
                for row in folded {
                    let key = match &row {
                        Row::Msg(i) => {
                            let m = &c.messages[*i];
                            row_key(m, t.env.result_of(&m.id, &c.messages))
                        }
                        Row::ToolRun { indices, is_tail } => {
                            tool_run_key(indices, *is_tail, c.streaming, has_partial, &c.messages, &t.env)
                        }
                        _ => tail_key(&row),
                    };
                    t.body.push(row);
                    t.body_keys.push(key);
                }
            }
            t.built = built;
        }
        let has_live_tool_tail = matches!(t.body.last(), Some(Row::ToolRun { is_tail: true, .. }));
        let show_older = chat.is_some_and(|c| c.has_more || c.loading_older);
        let mut rows = vec![Row::Top];
        if show_older {
            rows.push(Row::Older);
        }
        rows.extend_from_slice(&t.body);
        match chat {
            Some(c) => {
                if c.perm_request.is_some() {
                    rows.push(Row::Perm);
                }
                if !c.partial_thinking.is_empty() {
                    rows.push(Row::Thinking);
                }
                if !c.partial_text.is_empty() {
                    rows.push(Row::Partial);
                } else if c.streaming && c.perm_request.is_none() && !has_live_tool_tail {
                    rows.push(Row::Working);
                }
                // After the live reply, as the web's queued bubbles are.
                rows.extend((0..c.queued.len()).map(Row::Queued));
            }
            None => rows.push(Row::Loading),
        }
        rows.push(Row::Bottom);
        let mut keys = Vec::with_capacity(rows.len());
        keys.push(tail_key(&Row::Top));
        if show_older {
            let c = chat.unwrap();
            let remaining = c.total_messages.saturating_sub(c.messages.iter().filter(|m| !m.local).count());
            keys.push(older_key(c.has_more, c.loading_older, remaining));
        }
        keys.extend_from_slice(&t.body_keys);
        let tail_start = 1 + usize::from(show_older) + t.body.len();
        keys.extend(rows[tail_start..].iter().map(|r| match (r, chat) {
            (Row::Queued(i), Some(c)) => queued_key(&c.queued[*i]),
            _ => tail_key(r),
        }));

        if switched {
            t.session = id.to_owned();
            pane_list.reset(rows.len());
            pane_list.set_follow_mode(FollowMode::Tail);
        } else if keys != t.keys {
            for (range, count) in diff_splices(&t.keys, &keys) {
                pane_list.splice(range, count);
            }
        }
        t.rows = rows;
        t.keys = keys;
    }

    /// Counts how many visible rows `chat` produces after tool-run folding.
    fn folded_row_count(c: &crate::chat_state::Chat) -> usize {
        let visible: Vec<usize> = c
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m.parent_tool_use_id.is_none() && !m.is_tool_result)
            .map(|(i, _)| i)
            .collect();
        fold_tool_runs(&c.messages, &visible, c.streaming, !c.partial_text.is_empty()).len()
    }

    /// When tool folding compresses the initial tail window into just a few
    /// rows (e.g. a long streak of tool calls), automatically backfill older
    /// pages so the thread opens with real conversation context visible.
    pub(crate) fn maybe_backfill_history(&mut self, sid: &str, cx: &mut Context<Self>) {
        let should_fetch = self.chats.get(sid).is_some_and(|c| {
            c.loaded && c.has_more && !c.loading_older && c.auto_pages < 5 && Self::folded_row_count(c) < 6
        });
        if should_fetch {
            self.load_older_messages(sid.to_owned(), true, cx);
        }
    }

    /// Fetches the next page of older history (`before_seq`) from the session's
    /// host bridge and prepends it to the thread.
    pub(crate) fn load_older_messages(&mut self, sid: String, auto: bool, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get_mut(&sid) else { return };
        if chat.loading_older || !chat.has_more {
            return;
        }
        let Some(before_seq) = chat.oldest_seq() else {
            chat.has_more = false;
            return;
        };
        if auto && chat.auto_pages >= 5 {
            return;
        }
        if auto {
            chat.auto_pages += 1;
        }
        chat.loading_older = true;
        let port = self.port_for(&sid);
        let sid_req = sid.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { crate::api::fetch_older_messages(port, &sid_req, before_seq, 300) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let mut ok_added = false;
                if let Some(chat) = this.chats.get_mut(&sid) {
                    match res {
                        Ok((older, has_more)) => {
                            ok_added = chat.prepend_older(older, has_more) > 0;
                        }
                        Err(e) => {
                            eprintln!("codiby: load older messages for {sid}: {e}");
                            chat.loading_older = false;
                        }
                    }
                }
                if auto && ok_added {
                    this.maybe_backfill_history(&sid, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Row `ix` of the thread in `slot` (`0` = primary, `1..=2` = split panes).
    fn render_chat_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.render_chat_row_slot(0, ix, window, cx)
    }

    fn render_chat_row_slot(&mut self, slot: usize, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (row, sid, env) = {
            let t = self.pane_thread(slot).borrow();
            (t.rows.get(ix).cloned(), t.session.clone(), t.env.clone())
        };
        let col = div().w_full().min_w_0().max_w(px(864.)).px(px(16.));
        let center = |inner: Div| div().w_full().flex().justify_center().child(inner);
        let Some(row) = row else { return div().into_any_element() };
        let Some(c) = self.chats.get(&sid) else {
            return center(col.child(loading())).into_any_element();
        };
        let pane_list = self.pane_list(slot).clone();
        let el = match row {
            Row::Top => return div().w_full().h(px(12.)).into_any_element(),
            Row::Older => {
                let loading = c.loading_older;
                let remaining = c.total_messages.saturating_sub(c.messages.iter().filter(|m| !m.local).count());
                let sid_older = sid.clone();
                let label = if loading {
                    "Loading older messages…".to_owned()
                } else if remaining > 0 {
                    format!("Load older messages ({remaining} earlier)")
                } else {
                    "Load older messages".to_owned()
                };
                return div()
                    .w_full()
                    .py(px(8.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id(SharedString::from(format!("load-older-{sid}")))
                            .h(px(28.))
                            .px(px(12.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface_light())
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.5))
                            .text_color(theme::zinc_400())
                            .when(!loading, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_200()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.load_older_messages(sid_older.clone(), false, cx);
                                    }))
                            })
                            .when(loading, |d| d.child(tool_spinner(SharedString::from(format!("older-spin-{sid}")))))
                            .when(!loading, |d| d.child(icon(IconName::ChevronUp, 12., theme::zinc_500())))
                            .child(label),
                    )
                    .into_any_element();
            }
            Row::Bottom => return div().w_full().h(px(16.)).into_any_element(),
            Row::Msg(i) => c.messages.get(i).and_then(|m| {
                crate::selection::with_owner(m.id.clone().into(), crate::selection::order_base(i), || {
                    render_message_in_list(m, &c.messages, &env, Some(pane_list.clone()), window, cx)
                })
            }),
            Row::ToolRun { indices, is_tail } => {
                let live = is_tail && c.streaming && c.partial_text.is_empty();
                Some(tool_run_row(&indices, live, &c.messages, &env, pane_list, window, cx))
            }
            Row::Perm => c.perm_request.as_ref().map(|req| self.render_permission(&sid, req, cx)),
            Row::Thinking => Some(thought_row_in_list(&format!("thinking-{sid}"), &c.partial_thinking, Some(pane_list)).into_any_element()),
            Row::Partial => Some(assistant_text(&c.partial_text, env.streaming_ctx("partial"), window, cx).into_any_element()),
            Row::Working => Some(working_row().into_any_element()),
            Row::Queued(i) => c.queued.get(i).map(|q| {
                let (sid2, qid) = (sid.clone(), q.id.clone());
                let cancel: Rc<dyn Fn(&mut Window, &mut App)> = {
                    let weak = cx.entity().downgrade();
                    Rc::new(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| this.cancel_queued(&sid2, &qid, cx));
                    })
                };
                let (text, replies) = crate::reply::read_replies(&q.content);
                let body = user_body(&q.id, &text, &env, window, cx);
                user_bubble(&q.id, body, &replies, &q.images, open_image(&env), Some(cancel))
            }),
            Row::Loading => Some(loading().into_any_element()),
        };
        let is_find_match = self.active.as_deref() == Some(sid.as_str())
            && self.chat_find.as_ref().and_then(|f| f.matches.get(f.current).copied()) == Some(ix);
        let pal = self.active_space_palette();
        match el {
            Some(el) if is_find_match => center(
                col.pt(px(4.)).child(
                    div()
                        .rounded(px(8.))
                        .pl(px(8.))
                        .border_l_2()
                        .border_color(pal.accent)
                        .bg(theme::alpha(pal.accent, 0.06))
                        .child(el),
                ),
            )
            .into_any_element(),
            Some(el) => center(col.pt(px(4.)).child(el)).into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(crate) fn render_chat(&self, id: &str, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.is_session_empty(id);
        if is_empty {
            return div()
                .size_full()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .flex()
                        .child(div().flex_1().min_w_0().h_full().child(self.render_stage_body(cx)))
                        .children(self.render_drawer(false, cx)),
                )
                .children(self.render_terminals_bar(id, cx));
        }
        self.sync_thread(id, cx);
        let thread = list(self.chat_list.clone(), cx.processor(|this, ix, window, cx| this.render_chat_row(ix, window, cx))).size_full();
        div()
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(self.render_checklist_strip(id, cx))
                            .child(
                                div()
                                    .id("chat-scroll")
                                    .relative()
                                    .track_focus(&self.thread_focus)
                                    .key_context(if self.quotes.bar.is_some() { "ChatThread SelectionBar" } else { "ChatThread" })
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.thread_focus.focus(window, cx)))
                                    .on_scroll(cx.listener(|this, _, _, cx| this.dismiss_selection_bar(cx)))
                                    .flex_1()
                                    .min_w_0()
                                    .min_h_0()
                                    .w_full()
                                    .child(thread)
                                    .children(self.render_chat_find(cx)),
                            )
                    )
                    .children(self.render_drawer(false, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .max_w(px(896.))
                            .px(px(14.))
                            .pt(px(4.))
                            .pb(px(12.))
                            .children(self.render_suggestions(id, cx))
                            .child(self.render_composer(true, cx)),
                    ),
            )
            .children(self.render_terminals_bar(id, cx))
    }

    /// Renders 2 or 3 Dia-grouped sessions side by side as standalone floating
    /// cards (`card(theme::chat_card_bg())`), each with its own header bar,
    /// status dot, per-agent badges, virtualized thread, and composer.
    pub(crate) fn render_split_chats(
        &self,
        group: &[String],
        mut bottom_sheet: Option<AnyElement>,
        mut update_banner: Option<AnyElement>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pal = self.active_space_palette();
        let n = group.len().min(3);
        let mut row = div().size_full().min_w_0().flex().flex_row().gap(px(crate::ui::CARD_GAP));

        for (slot, sid) in group.iter().take(n).enumerate() {
            let focused = self.active.as_deref() == Some(sid.as_str());
            let is_empty = self.is_session_empty(sid);
            if !is_empty {
                self.sync_thread_slot(slot, sid, cx);
            }
            let sess = self.sessions.iter().find(|s| s.id == *sid);
            let title = sess.map(|s| s.name.clone()).unwrap_or_else(|| "Session".into());
            let is_bypass = sess.is_some_and(|s| s.permission_mode == "bypassPermissions");
            let dot = sess.map(|s| self.dot_state(s)).unwrap_or(crate::views::activity::Dot::Idle);
            let (dot_color, dot_filled) = match dot {
                crate::views::activity::Dot::Working => (theme::dot_run(), true),
                crate::views::activity::Dot::Waiting => (theme::dot_wait(), true),
                crate::views::activity::Dot::Error => (theme::dot_err(), true),
                crate::views::activity::Dot::Starting => (theme::dot_wait(), false),
                crate::views::activity::Dot::Done => (theme::dot_run(), false),
                crate::views::activity::Dot::Idle | crate::views::activity::Dot::Off => (theme::dot_idle(), false),
            };

            let focus_id = sid.clone();
            let ungroup_id = sid.clone();
            let empty_click_id = sid.clone();

            let pane_header = div()
                .id(SharedString::from(format!("split-hdr-{sid}")))
                .relative()
                .h(px(crate::ui::CARD_BAR_H))
                .w_full()
                .flex_none()
                .px(px(12.))
                .border_b_1()
                .border_color(theme::card_line())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .when(!focused, |d| d.cursor_pointer())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        if this.active.as_deref() != Some(focus_id.as_str()) {
                            this.select_session(focus_id.clone(), cx);
                        } else if this.spaces.split_grip_hover {
                            // The grip starts a pane drag, not a window move.
                        } else if ev.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .when(slot == 0, |d| d.children(self.render_sidebar_expand_btn(cx)))
                        .children(self.render_space_tag(Some(&sid)))
                        .child(
                            div()
                                .id(SharedString::from(format!("split-grip-{sid}")))
                                .flex_none()
                                .h(px(22.))
                                .w(px(14.))
                                .rounded(px(5.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_grab()
                                .hover(|s| s.bg(theme::card_surface_2()))
                                .tooltip(|window, cx| Tooltip::new("Drag to reorder").build(window, cx))
                                .on_hover(cx.listener(|this, hovered: &bool, _, _| this.spaces.split_grip_hover = *hovered))
                                .on_drag(crate::spaces::SplitPaneDrag { id: sid.clone(), title: title.to_string() }, |d, _, _, cx| {
                                    let name = d.title.clone();
                                    cx.new(move |_| crate::groups_ui::GroupDragGhost(name))
                                })
                                .child(icon(IconName::GripVertical, 12., theme::ink_muted())),
                        )
                        .child(
                            div()
                                .size(px(6.5))
                                .flex_none()
                                .rounded_full()
                                .border_1()
                                .border_color(dot_color)
                                .when(dot_filled, |d| d.bg(dot_color)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(if focused { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                .text_color(if focused { theme::ink() } else { theme::ink_muted() })
                                .child(title.clone()),
                        )
                        .when(is_bypass, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .h(px(20.))
                                    .px(px(6.))
                                    .rounded(px(5.))
                                    .bg(theme::amber_300_10())
                                    .flex()
                                    .items_center()
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::amber_300())
                                    .child("Bypass"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(focused, |d| {
                            d.children({
                                #[cfg(target_os = "macos")]
                                {
                                    self.render_detached_browser_chip(cx)
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    None::<AnyElement>
                                }
                            })
                            .children(self.render_remote_status())
                            .when(!self.connected, |d| d.child(div().size(px(6.5)).rounded_full().bg(theme::dot_err())))
                            .child(self.render_header_chips(cx))
                        })
                        .child({
                            let swap_id = sid.clone();
                            let last = slot + 1 == n;
                            div()
                                .id(SharedString::from(format!("split-swap-{sid}")))
                                .size(px(22.))
                                .flex_none()
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::card_surface_2()))
                                .cursor_pointer()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(if last { "Swap with the pane on the left" } else { "Swap with the pane on the right" }).build(window, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.swap_split_pane(&swap_id, cx);
                                }))
                                .child(icon(IconName::ArrowLeftRight, 12., theme::ink_muted()))
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("split-ungroup-{sid}")))
                                .size(px(22.))
                                .flex_none()
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::card_surface_2()))
                                .cursor_pointer()
                                .tooltip(|window, cx| Tooltip::new("Remove from split").build(window, cx))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ungroup_session(&ungroup_id, cx);
                                }))
                                .child(icon(IconName::X, 12., theme::ink_muted())),
                        ),
                );

            let pane_banner = if focused { update_banner.take() } else { None };
            let pane_sheet = if focused { bottom_sheet.take() } else { None };

            let body: AnyElement = if is_empty {
                if focused {
                    div().flex_1().min_h_0().min_w_0().w_full().child(self.render_stage_body(cx)).into_any_element()
                } else {
                    let cwd_label = sess
                        .map(|s| s.cwd.as_str())
                        .filter(|c| !c.is_empty())
                        .map(crate::format::short_cwd)
                        .unwrap_or_else(|| "folder".into());
                    let prov_id = sess
                        .map(|s| s.provider.as_str())
                        .filter(|p| !p.is_empty())
                        .unwrap_or("claude");
                    let prov_label = crate::new_session::provider_label(prov_id);
                    div()
                        .id(SharedString::from(format!("split-empty-{sid}")))
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                this.select_session(empty_click_id.clone(), cx);
                                this.composer.update(cx, |s, cx| s.focus(window, cx));
                            }),
                        )
                        .child(
                            div()
                                .w_full()
                                .max_w(px(720.))
                                .px(px(16.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .px(px(12.))
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_x(px(8.))
                                        .text_size(px(22.))
                                        .font_weight(FontWeight::LIGHT)
                                        .text_color(theme::zinc_400())
                                        .child("New session in")
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_color(theme::zinc_200())
                                                .child(icon(IconName::FolderClosed, 18., theme::zinc_500()))
                                                .child(cwd_label),
                                        )
                                        .child("with")
                                        .child(div().text_color(theme::zinc_200()).child(prov_label)),
                                )
                                .child(self.render_composer_inactive(sid, false, cx)),
                        )
                        .into_any_element()
                }
            } else {
                let thread = list(
                    self.pane_list(slot).clone(),
                    cx.processor(move |this, ix, window, cx| this.render_chat_row_slot(slot, ix, window, cx)),
                )
                .size_full();

                let pane_focus_id = sid.clone();
                let scroll_box = div()
                    .id(SharedString::from(format!("split-scroll-{slot}")))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(focused, |d| {
                        d.track_focus(&self.thread_focus)
                            .key_context(if self.quotes.bar.is_some() { "ChatThread SelectionBar" } else { "ChatThread" })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            if this.active.as_deref() != Some(pane_focus_id.as_str()) {
                                this.select_session(pane_focus_id.clone(), cx);
                            }
                            this.thread_focus.focus(window, cx);
                        }),
                    )
                    .on_scroll(cx.listener(|this, _, _, cx| this.dismiss_selection_bar(cx)))
                    .child(thread)
                    .when(focused, |d| d.children(self.render_chat_find(cx)));

                let bottom: AnyElement = div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .max_w(px(896.))
                            .px(px(14.))
                            .pt(px(4.))
                            .pb(px(12.))
                            .children(self.render_suggestions(&sid, cx))
                            .child(if focused {
                                self.render_composer(true, cx).into_any_element()
                            } else {
                                self.render_composer_inactive(sid, true, cx).into_any_element()
                            }),
                    )
                    .into_any_element();

                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(self.render_checklist_strip(sid, cx))
                    .child(div().flex_1().min_h_0().min_w_0().flex().child(scroll_box))
                    .child(bottom)
                    .into_any_element()
            };

            let drop_target = sid.clone();
            let over_target = sid.clone();
            let accent = pal.accent;
            let agent_card = crate::ui::card(theme::chat_card_bg())
                .id(SharedString::from(format!("split-card-{sid}")))
                .relative()
                .drag_over::<crate::spaces::SplitPaneDrag>(move |s, d, _, _| {
                    if d.id != over_target { s.border_2().border_color(accent) } else { s }
                })
                .on_drop(cx.listener(move |this, d: &crate::spaces::SplitPaneDrag, _, cx| {
                    this.spaces.split_grip_hover = false;
                    this.reorder_split_pane(&d.id, &drop_target, cx);
                }))
                .flex_1()
                .min_w_0()
                .h_full()
                .when(focused, |d| {
                    d.shadow(vec![
                        BoxShadow {
                            color: hsla(0., 0., 0., if theme::is_light() { 0.16 } else { 0.56 }),
                            offset: point(px(0.), px(8.)),
                            blur_radius: px(24.),
                            spread_radius: px(-2.),
                            inset: false,
                        },
                        BoxShadow {
                            color: theme::alpha(pal.accent, if theme::is_light() { 0.12 } else { 0.16 }).into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(14.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                    ])
                })
                .when(!focused, |d| {
                    d.shadow(vec![BoxShadow {
                        color: hsla(0., 0., 0., if theme::is_light() { 0.05 } else { 0.20 }),
                        offset: point(px(0.), px(2.)),
                        blur_radius: px(8.),
                        spread_radius: px(-2.),
                        inset: false,
                    }])
                })
                .child(pane_header)
                .children(pane_banner)
                .child(body)
                .when(focused, |d| d.children(self.render_terminals_bar(sid, cx)))
                .children(pane_sheet);

            row = row.child(agent_card);
        }

        row
    }

    /// The list row that shows message `id` of the active thread.
    pub(crate) fn thread_row_of(&self, id: &str) -> Option<usize> {
        let t = self.thread.borrow();
        let c = self.chats.get(&t.session)?;
        t.rows.iter().position(|r| match r {
            Row::Msg(i) => c.messages.get(*i).is_some_and(|m| m.id == id),
            Row::ToolRun { indices, .. } => indices.iter().any(|&i| c.messages.get(i).is_some_and(|m| m.id == id)),
            _ => false,
        })
    }

    /// Follows the end of the thread again, as after opening it.
    pub(crate) fn chat_follow(&self) {
        self.chat_list.set_follow_mode(FollowMode::Tail);
    }

    pub(crate) fn open_chat_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.chat_find {
            f.input.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in chat…"));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _window, cx| match ev {
            InputEvent::Change => this.recompute_chat_find(cx),
            InputEvent::PressEnter { shift, .. } => this.step_chat_find(if *shift { -1 } else { 1 }, cx),
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.chat_find = Some(ChatFind { input, matches: Vec::new(), current: 0, _sub: sub });
        cx.notify();
    }

    pub(crate) fn close_chat_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_find.take().is_some() {
            self.composer.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
        }
    }

    fn recompute_chat_find(&mut self, cx: &mut Context<Self>) {
        let query = self
            .chat_find
            .as_ref()
            .map(|f| f.input.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let matches = if query.is_empty() {
            Vec::new()
        } else {
            let t = self.thread.borrow();
            let c = self.chats.get(&t.session);
            t.rows
                .iter()
                .enumerate()
                .filter_map(|(ix, row)| {
                    let Row::Msg(mi) = row else { return None };
                    let m = c?.messages.get(*mi)?;
                    let hay = m.text().to_lowercase();
                    hay.contains(&query).then_some(ix)
                })
                .collect()
        };
        if let Some(f) = &mut self.chat_find {
            f.matches = matches;
            f.current = f.matches.len().saturating_sub(1);
            if let Some(&row_ix) = f.matches.get(f.current) {
                self.chat_list.scroll_to_reveal_item(row_ix);
            }
        }
        cx.notify();
    }

    pub(crate) fn step_chat_find(&mut self, dir: isize, cx: &mut Context<Self>) {
        let Some(f) = &mut self.chat_find else { return };
        if f.matches.is_empty() {
            return;
        }
        let n = f.matches.len() as isize;
        f.current = ((f.current as isize + dir).rem_euclid(n)) as usize;
        let row_ix = f.matches[f.current];
        self.chat_list.scroll_to_reveal_item(row_ix);
        cx.notify();
    }

    fn render_chat_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.chat_find.as_ref()?;
        let pal = self.active_space_palette();
        let query_empty = f.input.read(cx).value().trim().is_empty();
        let count_str = if query_empty {
            String::new()
        } else if f.matches.is_empty() {
            "0/0".into()
        } else {
            format!("{}/{}", f.current + 1, f.matches.len())
        };
        let btn = |id: &'static str, glyph: IconName| {
            div()
                .id(id)
                .size(px(22.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .child(icon(glyph, 13., theme::zinc_400()))
        };
        Some(
            div()
                .id("chat-find-bar")
                .occlude()
                .absolute()
                .top(px(8.))
                .right(px(14.))
                .w(px(310.))
                .h(px(34.))
                .px(px(8.))
                .rounded(px(9.))
                .bg(theme::rgb(0x1c1d22))
                .border_1()
                .border_color(if pal.is_tinted { pal.accent_border } else { theme::border_light() })
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.42),
                    offset: point(px(0.), px(8.)),
                    blur_radius: px(22.),
                    spread_radius: px(-6.),
                    inset: false,
                }])
                .flex()
                .items_center()
                .gap(px(5.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    let m = ev.keystroke.modifiers;
                    if ev.keystroke.key == "escape" {
                        this.close_chat_find(window, cx);
                        cx.stop_propagation();
                    } else if ev.keystroke.key == "g" && m.secondary(cx) && !m.alt && !(cfg!(target_os = "macos") && m.control) {
                        this.step_chat_find(if m.shift { -1 } else { 1 }, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(icon(IconName::Search, 13., theme::zinc_500()))
                .child(div().flex_1().min_w_0().child(Input::new(&f.input).appearance(false).text_size(px(12.))))
                .when(!count_str.is_empty(), |d| {
                    d.child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(count_str))
                })
                .child(btn("chat-find-prev", IconName::ChevronUp).on_click(cx.listener(|this, _, _, cx| this.step_chat_find(-1, cx))))
                .child(btn("chat-find-next", IconName::ChevronDown).on_click(cx.listener(|this, _, _, cx| this.step_chat_find(1, cx))))
                .child(btn("chat-find-close", IconName::X).on_click(cx.listener(|this, _, window, cx| this.close_chat_find(window, cx))))
                .into_any_element(),
        )
    }
}

fn loading() -> impl IntoElement {
    div().py(px(40.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…")
}

impl CodibyApp {
    /// What the figures in `session_id`'s messages can do: send the reader's
    /// pick as the next message, open a file or another session.
    pub(crate) fn markdown_actions(&self, session_id: &str, cx: &mut Context<Self>) -> std::rc::Rc<Actions> {
        let weak = cx.entity().downgrade();
        let sid = session_id.to_owned();
        let cwd = self.sessions.iter().find(|s| s.id == sid).map(|s| s.cwd.clone()).unwrap_or_default();
        let names: std::collections::HashMap<String, String> = self.sessions.iter().map(|s| (s.id.clone(), s.name.clone())).collect();
        std::rc::Rc::new(Actions {
            send: Box::new({
                let (weak, sid) = (weak.clone(), sid.clone());
                move |text, _, cx| {
                    let _ = weak.update(cx, |this, _| this.client_for(&sid).send_message(&sid, &text));
                }
            }),
            open_file: Box::new({
                let weak = weak.clone();
                move |path, _line, _, cx| {
                    let path = if path.starts_with('/') || cwd.is_empty() { path } else { format!("{}/{path}", cwd.trim_end_matches('/')) };
                    let _ = weak.update(cx, |this, cx| this.open_file(path, cx));
                }
            }),
            open_session: Box::new(move |id, _, cx| {
                let _ = weak.update(cx, |this, cx| this.open_session(id, cx));
            }),
            session_name: Box::new(move |id| names.get(id).cloned()),
            open_image: {
                let (weak, sid) = (cx.entity().downgrade(), session_id.to_owned());
                Rc::new(move |key, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.open_image(&sid, &key, window, cx));
                })
            },
            open_mockup: {
                let (weak, sid) = (cx.entity().downgrade(), session_id.to_owned());
                Rc::new(move |name, html, _window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        #[cfg(target_os = "macos")]
                        this.open_mockup(&sid, &name, &html, cx);
                        #[cfg(not(target_os = "macos"))]
                        {
                            let _ = (&sid, &name, &html, cx);
                        }
                    });
                })
            },
        })
    }
}

/// One thread entry. `all` is the whole thread `env` was built from, so a
/// tool call can find its result.
pub(crate) fn render_message_in_list(
    m: &ChatMessage,
    all: &[ChatMessage],
    env: &ThreadEnv,
    pane_list: Option<ListState>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if m.is_tool_result || env.hidden.contains(&m.id) {
        return None;
    }
    if m.is_terminal {
        return crate::terminal::render_terminal_bubble(m);
    }
    let text = m.text();
    Some(match m.role.as_str() {
        "user" => {
            let (body, replies) = crate::reply::read_replies(&text);
            let body = user_body(&m.id, &body, env, window, cx);
            user_bubble(&m.id, body, &replies, &m.images, open_image(env), None)
        }
        "system" if !m.images.is_empty() => {
            // A picture posted into the chat (`post_image_to_session`).
            let open = open_image(env);
            div()
                .w_full()
                .py(px(8.))
                .px(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(div().flex().flex_wrap().justify_center().gap(px(6.)).children(
                    m.images.iter().enumerate().map(|(i, im)| crate::images::thumb(&crate::images::key(&m.id, i), im, 800., 288., false, open.clone())),
                ))
                .when(!text.is_empty(), |d| {
                    d.child(div().max_w(relative(0.75)).text_size(px(11.)).text_color(theme::zinc_500()).child(text))
                })
                .into_any_element()
        }
        "system" => div()
            .w_full()
            .py(px(4.))
            .flex()
            .justify_center()
            .text_size(px(11.))
            .text_color(theme::zinc_500())
            .child(text)
            .into_any_element(),
        _ if m.is_thinking => thought_row_in_list(&m.id, &text, pane_list).into_any_element(),
        _ if m.tool_name.is_some() => {
            let result = env.result_of(&m.id, all);
            if let Some(bar) = mockup_write_row(m, result, open_mockup_fn(env)) {
                bar
            } else {
                tool_row_in_list(m, result, open_image(env), pane_list, window, cx)
            }
        }
        _ => assistant_text(&text, env.ctx(m.id.clone()), window, cx).into_any_element(),
    })
}

fn open_image(env: &ThreadEnv) -> Option<Rc<dyn Fn(String, &mut Window, &mut App)>> {
    env.actions.as_ref().map(|a| a.open_image.clone())
}

fn open_mockup_fn(env: &ThreadEnv) -> Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>> {
    env.actions.as_ref().map(|a| a.open_mockup.clone())
}

/// Compact clickable card for a completed `mockup_write` tool call so the user
/// can reopen the mockup in the embedded preview panel at any time.
fn mockup_write_row(
    m: &ChatMessage,
    result: Option<&ChatMessage>,
    open: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
) -> Option<AnyElement> {
    let tool = m.tool_name.as_deref()?;
    if !tool.ends_with("mockup_write") {
        return None;
    }
    if result.is_some_and(|r| r.is_error) {
        return None;
    }
    let input = m.tool_input.as_ref()?;
    let name = input.get("name").and_then(Value::as_str)?.trim();
    let html = input.get("html").and_then(Value::as_str)?;
    if name.is_empty() {
        return None;
    }
    let size = if html.len() < 1024 {
        format!("{} B", html.len())
    } else {
        format!("{} KB", (html.len() + 512) / 1024)
    };
    let name_owned = name.to_owned();
    let html_owned = html.to_owned();
    let violet = theme::rgb(0xa78bfa);
    Some(
        div()
            .id(SharedString::from(format!("mockup-card-{}", m.id)))
            .w_full()
            .my(px(4.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(10.))
            .bg(theme::surface_light())
            .border_1()
            .border_color(theme::alpha(violet, 0.28))
            .hover(|s| s.bg(theme::surface_lighter()).border_color(theme::alpha(violet, 0.5)))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(8.))
            .on_click(move |_, window, cx| {
                if let Some(open) = &open {
                    open(name_owned.clone(), html_owned.clone(), window, cx);
                }
            })
            .child(icon(IconName::LayoutGrid, 14., violet))
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_200()).child(name.to_owned()))
            .child(div().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_500()).child(size))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(violet)
                    .child("Open preview")
                    .child(icon(IconName::SquareArrowOutUpRight, 11.5, violet)),
            )
            .into_any_element(),
    )
}

/// A user bubble (`MessageBubble.tsx`): its pictures, then its text. With
/// `cancel` it is a queued one: dimmed, dashed, a `Queued` line and an `×`.
pub(crate) fn user_bubble(
    id: &str,
    body: Option<AnyElement>,
    replies: &[crate::reply::MessageReply],
    images: &[crate::api::WireImage],
    open: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    cancel: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
) -> AnyElement {
    let pending = cancel.is_some();
    let group = SharedString::from(format!("user-bubble-{id}"));
    let bubble = div()
        .px(px(14.))
        .py(px(8.))
        .rounded(px(16.))
        .rounded_br(px(4.))
        .bg(theme::user_bubble())
        .border_1()
        .border_color(theme::user_bubble_border())
        .text_size(px(13.))
        .line_height(relative(1.625))
        .text_color(theme::zinc_300())
        .when(pending, |d| d.opacity(0.5).border_1().border_dashed().border_color(theme::rgba(0xfb718566)))
        .when(!replies.is_empty(), |d| {
            d.child(div().mb(px(8.)).flex().flex_col().gap(px(6.)).children(
                replies.iter().enumerate().map(|(i, r)| crate::quote_ui::reply_card(r, (replies.len() > 1).then_some(i), None)),
            ))
        })
        .when(!images.is_empty(), |d| {
            d.child(div().flex().flex_wrap().gap(px(6.)).when(body.is_some() || pending, |d| d.mb(px(6.))).children(
                images.iter().enumerate().map(|(i, im)| crate::images::thumb(&crate::images::key(id, i), im, 560., 160., true, open.clone())),
            ))
        })
        .children(body)
        .when(pending, |d| {
            d.child(
                div()
                    .mt(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(10.))
                    .text_color(theme::alpha(theme::rgb(0x93c5fd), 0.7))
                    .child(div().size(px(6.)).rounded_full().bg(theme::alpha(theme::blue_400(), 0.6)))
                    .child("QUEUED"),
            )
        });
    let mut wrap = div().id(group.clone()).group(group.clone()).relative().max_w(relative(0.75)).child(bubble);
    if let Some(cancel) = cancel {
        wrap = wrap.child(
            div()
                .id(SharedString::from(format!("cancel-queued-{id}")))
                .absolute()
                .top(px(-6.))
                .left(px(-6.))
                .size(px(20.))
                .rounded_full()
                .bg(theme::rgb(0x09090b))
                .border_1()
                .border_color(theme::alpha(theme::rgb(0x3b82f6), 0.4))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .text_color(theme::alpha(theme::rgb(0x93c5fd), 0.8))
                .cursor_pointer()
                // `opacity-0 group-hover:opacity-100`; snapshots show it.
                .when(!cfg!(feature = "snapshot"), |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    cancel(window, cx);
                })
                .child("×"),
        );
    }
    div().w_full().flex().justify_end().py(px(6.)).child(wrap).into_any_element()
}

/// A user message's own text: Markdown in `text-zinc-200`, as the web
/// renders it, so it can be selected and quoted like a reply.
fn user_body(id: &str, text: &str, env: &ThreadEnv, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if text.is_empty() {
        return None;
    }
    Some(div().text_color(theme::zinc_200()).child(markdown::render(text, &env.ctx(id.to_owned()), window, cx)).into_any_element())
}

/// `text-[13px] text-zinc-300 leading-relaxed` around the message markdown.
pub(crate) fn assistant_text(text: &str, ctx: MdCtx, window: &mut Window, cx: &mut App) -> impl IntoElement {
    div()
        .w_full()
        .py(px(4.))
        .pr(px(32.))
        .text_size(px(13.))
        .line_height(relative(1.625))
        .text_color(theme::zinc_300())
        .child(markdown::render(text, &ctx, window, cx))
}

pub(crate) fn markdown_style() -> TextViewStyle {
    TextViewStyle {
        heading_base_font_size: px(13.),
        heading_font_size: Some(std::sync::Arc::new(|level, _| match level {
            1 => px(18.),
            2 => px(16.),
            3 => px(14.),
            _ => px(13.),
        })),
        ..TextViewStyle::default()
    }
}

pub(crate) fn thought_row_in_list(id: &str, text: &str, pane_list: Option<ListState>) -> impl IntoElement {
    let key = format!("thought-open:{id}");
    let open = markdown::state::get::<Option<bool>>(&key).unwrap_or(false);
    let trimmed = text.trim();
    let first = trimmed.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_owned();
    let header = div()
        .id(SharedString::from(format!("thought-{id}")))
        .w_full()
        .py(px(4.))
        .px(px(4.))
        .mx(px(-4.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::alpha(theme::surface_lighter(), 0.45)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, _| {
            markdown::state::set(&key, Some(!open));
            if let Some(list) = &pane_list {
                list.remeasure();
            }
            window.refresh();
        })
        .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_500()))
        .child(icon(IconName::Sparkles, 12., theme::zinc_500()))
        .child(div().flex_none().text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_500()).child("THOUGHT"))
        .when(!open, |d| {
            d.child(div().flex_1().min_w_0().truncate().italic().text_color(Hsla::from(theme::zinc_500()).opacity(0.8)).child(first))
        });

    let mut col = div().w_full().flex().flex_col().child(header);
    if open && !trimmed.is_empty() {
        col = col.child(
            div()
                .ml(px(7.))
                .mt(px(2.))
                .mb(px(6.))
                .pl(px(12.))
                .py(px(4.))
                .border_l_2()
                .border_color(theme::border_light())
                .text_size(px(12.))
                .line_height(px(18.))
                .italic()
                .text_color(theme::zinc_400())
                .child(trimmed.to_owned()),
        );
    }
    col
}

/// Animated teal loader matching Electron's `ToolSteps` (`RunLine`) spinner.
pub(crate) fn tool_spinner(id: impl Into<ElementId>) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            svg()
                .path(IconName::LoaderCircle.path())
                .size(px(13.))
                .text_color(gpui_kit::rgb(0x2dd4bf))
                .with_animation(
                    id,
                    Animation::new(std::time::Duration::from_millis(850)).repeat(),
                    |el, delta| el.with_transformation(Transformation::rotate(percentage(delta))),
                ),
        )
}

/// Live fallback indicator while the model is thinking/working before emitting
/// its first tool call or text delta.
fn working_row() -> impl IntoElement {
    div()
        .w_full()
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(theme::zinc_500())
        .child(tool_spinner("chat-working-spin"))
        .child("Working…")
}

/// Collapsed/expandable run of consecutive tool calls (and interleaved
/// thoughts), matching Electron's `ToolSteps` / `RunLine`:
/// - Running: `◌ 🔧 <current tool label>   [N failed] ›`
/// - Settled: `› 🔧 Used N tools           [N failed]`
fn tool_run_row(
    indices: &[usize],
    live: bool,
    all: &[ChatMessage],
    env: &ThreadEnv,
    pane_list: ListState,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let items: Vec<&ChatMessage> = indices.iter().filter_map(|&i| all.get(i)).collect();
    let Some(first) = items.first() else { return div().into_any_element() };
    let first_id = first.id.clone();
    let key = format!("tool-run-open:{first_id}");
    let open = markdown::state::get::<Option<bool>>(&key).unwrap_or(false);

    let mut tool_count = 0usize;
    let mut failed_count = 0usize;
    let mut single_tool: Option<&ChatMessage> = None;
    for m in &items {
        if m.is_thinking {
            continue;
        }
        tool_count += 1;
        single_tool = Some(m);
        if env.result_of(&m.id, all).is_some_and(|r| r.is_error) {
            failed_count += 1;
        }
    }
    // Only an active tail run spins; earlier turns with background/daemon tools stay settled.
    let running = live;
    // A lone settled tool (e.g. [thought, tool]) reads clearer as itself than "Used 1 tool".
    if !running && tool_count == 1 {
        if let Some(m) = single_tool {
            return tool_row_in_list(m, env.result_of(&m.id, all), open_image(env), Some(pane_list), window, cx);
        }
    }
    let has_history = items.len() > 1 || !running;

    // Latest active item for the live running ticker line.
    let current = items.last().copied().unwrap_or(first);
    let current_running = if current.is_thinking {
        running
    } else {
        env.result_of(&current.id, all).is_none()
    };
    let live_label = tool_step_label(current, current_running);
    let settled_label = if tool_count == 1 {
        "Used 1 tool".to_string()
    } else {
        format!("Used {tool_count} tools")
    };

    let list_toggle = pane_list.clone();
    let key_toggle = key.clone();
    let header = div()
        .id(SharedString::from(format!("tool-run-{first_id}")))
        .w_full()
        .h(px(28.))
        .pr(px(8.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(theme::zinc_500())
        .when(has_history, |d| {
            d.cursor_pointer()
                .hover(|s| s.text_color(theme::zinc_300()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, _| {
                    markdown::state::set(&key_toggle, Some(!open));
                    list_toggle.remeasure();
                    window.refresh();
                })
        })
        .child(if running {
            tool_spinner(SharedString::from(format!("tool-run-spin-{first_id}"))).into_any_element()
        } else {
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 13., theme::zinc_600()))
                .into_any_element()
        })
        .child(icon(IconName::Wrench, 12., theme::zinc_500()))
        .child(if running {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_size(px(11.5))
                .text_color(theme::zinc_500())
                .child(live_label)
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .text_color(theme::zinc_400())
                .child(settled_label)
        })
        .when(failed_count > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .px(px(7.))
                    .h(px(18.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::alpha(theme::red_400(), 0.25))
                    .flex()
                    .items_center()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(11.))
                    .text_color(theme::red_400())
                    .child(format!("{failed_count} failed")),
            )
        })
        .when(running && has_history, |d| {
            d.child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_600()))
        });

    let mut col = div().w_full().py(px(2.)).flex().flex_col().child(header);
    if open && has_history {
        let mut steps = div()
            .ml(px(7.))
            .mt(px(2.))
            .mb(px(4.))
            .pl(px(12.))
            .border_l_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(1.));
        for m in items {
            // Finished reasoning doesn't clutter the expanded step list (matching Electron `ToolSteps`).
            if m.is_thinking && !running {
                continue;
            }
            if m.is_thinking {
                steps = steps.child(thought_row_in_list(&m.id, &m.text(), Some(pane_list.clone())));
            } else {
                steps = steps.child(tool_row_in_list(m, env.result_of(&m.id, all), open_image(env), Some(pane_list.clone()), window, cx));
            }
        }
        col = col.child(steps);
    }
    col.into_any_element()
}

/// A tool call: one line, and on click (`MessageBubble.tsx`) its input and result.
fn tool_row_in_list(
    m: &ChatMessage,
    result: Option<&ChatMessage>,
    open_image: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pane_list: Option<ListState>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    // In the process-wide store: a row scrolled out of the list is dropped
    // with its element state, and must come back as the reader left it.
    let key = format!("tool-open:{}", m.id);
    let open = markdown::state::get::<Option<bool>>(&key).unwrap_or_else(|| {
        // Snapshots can show every tool call opened.
        cfg!(feature = "snapshot") && std::env::var_os("CODIBY_SNAPSHOT_TOOLS_OPEN").is_some()
    });
    let name = m.tool_name.clone().unwrap_or_default();
    if name == "AskUserQuestion" {
        let (key, list) = (key.clone(), pane_list.clone());
        let toggle = move |_: &ClickEvent, window: &mut Window, _: &mut App| {
            markdown::state::set(&key, Some(!open));
            if let Some(list) = &list {
                list.remeasure();
            }
            window.refresh();
        };
        let answer = result.map(|r| (r.text(), r.is_error));
        if let Some(row) = crate::permission::question_row(&m.id, m.tool_input.as_ref(), answer, open, toggle) {
            return row;
        }
    }
    let detail = m
        .tool_input
        .as_ref()
        .and_then(|v| {
            ["file_path", "Path", "command", "pattern", "path", "url", "description", "query"]
                .iter()
                .find_map(|k| v.get(*k).and_then(Value::as_str).map(str::to_owned))
        })
        .unwrap_or_default();
    let row = div()
        .id(SharedString::from(format!("tool-{}", m.id)))
        .w_full()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, _| {
            markdown::state::set(&key, Some(!open));
            if let Some(list) = &pane_list {
                list.remeasure();
            }
            window.refresh();
        })
        .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_600()))
        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(name.clone()))
        .when(!open, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(11.5))
                    .text_color(theme::zinc_500())
                    .child(detail),
            )
        })
        .when(result.is_some_and(|r| r.is_error), |d| {
            d.child(div().text_size(px(10.)).px(px(5.)).rounded(px(4.)).bg(theme::red_500_10()).text_color(theme::red_400()).child("error"))
        });
    let mut col = div().w_full().flex().flex_col().child(row);
    if open {
        col = col.child(tool_details(&name, m.tool_input.as_ref(), result, open_image));
    }
    col.into_any_element()
}

/// The expanded body: the input in the shape that reads best for the tool,
/// then the result.
fn tool_details(name: &str, input: Option<&Value>, result: Option<&ChatMessage>, open: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>) -> impl IntoElement {
    let s = |k: &str| input.and_then(|v| v.get(k)).and_then(Value::as_str);
    let block = |text: String, color: Rgba| {
        div()
            .w_full()
            .max_h(px(320.))
            .overflow_hidden()
            .rounded(px(4.))
            .border_1()
            .border_color(theme::border())
            .bg(gpui_kit::rgb(0x0d0d0d))
            .px(px(12.))
            .py(px(8.))
            .font_family(theme::FONT_MONO)
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(color)
            .child(text)
    };
    let clip = |t: &str, n: usize| if t.chars().count() > n { format!("{}…", t.chars().take(n).collect::<String>()) } else { t.to_owned() };
    let mut body = div().ml(px(18.)).mt(px(2.)).mb(px(4.)).flex().flex_col().gap(px(4.));
    let file_path = s("file_path").or_else(|| s("Path")).or_else(|| s("path"));
    if let Some(fp) = file_path {
        body = body.child(div().font_family(theme::FONT_MONO).text_size(px(10.)).text_color(theme::zinc_500()).truncate().child(fp.to_owned()));
    }
    let result_pics = result.and_then(|r| crate::images::tool_result_images(r).map(|p| (r, p)));
    let local_read_pic = if result_pics.is_none() && !result.is_some_and(|r| r.is_error) && crate::images::is_read_tool(name) {
        file_path
            .filter(|fp| crate::images::is_image_path(fp))
            .and_then(|fp| crate::images::get_file(fp).map(|pic| (fp, pic)))
    } else {
        None
    };

    if let Some((img_path, pic)) = local_read_pic {
        let dims = format!("{} × {}", pic.width as u32, pic.height as u32);
        body = body.child(
            div()
                .w_full()
                .rounded(px(4.))
                .border_1()
                .border_color(theme::border())
                .bg(gpui_kit::rgb(0x0d0d0d))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(crate::images::file_thumb(img_path, &pic, 760., 360., open.clone()))
                .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(dims)),
        );
        return body;
    }

    match (name, s("old_string"), s("new_string"), s("command"), s("content")) {
        ("Edit", Some(old), Some(new), _, _) => {
            body = body.child(crate::diff_view::render(old, new, 320.));
        }
        ("Bash", _, _, Some(cmd), _) => body = body.child(block(format!("$ {cmd}"), theme::green_400())),
        ("Write", _, _, _, Some(content)) => body = body.child(block(clip(content, 10000), theme::zinc_300())),
        _ if crate::images::is_read_tool(name) && result_pics.is_some() => {}
        _ => {
            if let Some(v) = input.filter(|v| !v.is_null()) {
                let pretty = serde_json::to_string_pretty(v).unwrap_or_default();
                body = body.child(block(clip(&pretty, 4000), theme::zinc_500()));
            }
        }
    }
    if let Some((r, pics)) = result_pics {
        // `ToolResultContent`: the pictures and the text beside them, not the JSON.
        let open = open.clone();
        body = body.child(
            div()
                .w_full()
                .rounded(px(4.))
                .border_1()
                .border_color(theme::border())
                .bg(gpui_kit::rgb(0x0d0d0d))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(pics.images.iter().enumerate().map(|(i, im)| crate::images::thumb(&crate::images::key(&r.id, i), im, 760., 320., false, open.clone())))
                .when(!pics.text.is_empty(), |d| {
                    d.child(div().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_400()).child(clip(&pics.text, 6000)))
                }),
        );
    } else if let Some(r) = result {
        let text = r.text();
        if !text.trim().is_empty() {
            body = body.child(block(clip(text.trim_end(), 6000), if r.is_error { theme::red_400() } else { theme::zinc_400() }));
        }
    }
    body
}

/// Hooks the perf harness (`perf.rs`) drives the thread through.
#[cfg(feature = "snapshot")]
impl CodibyApp {
    pub(crate) fn chat_loaded(&mut self, _id: &str) {}
    /// Scrolls to `y` px from the top of the thread (all rows measured: see
    /// `markdown_pages`).
    pub(crate) fn chat_scroll_to(&mut self, y: f32, cx: &mut Context<Self>) {
        // The list must hold this thread's rows before it can be scrolled.
        if let Some(id) = self.active.clone() {
            self.sync_thread(&id, cx);
        }
        self.chat_list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        self.chat_list.scroll_by(px(y));
    }
    pub(crate) fn chat_prepended(&mut self, _id: &str, _n: usize) {}
    pub(crate) fn perf_scroll_top(&mut self) {
        self.chat_list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        self.perf_last_scroll.set(-1.);
    }
    pub(crate) fn perf_scroll_bottom(&mut self) {
        self.chat_follow();
    }
    pub(crate) fn perf_scroll_height(&self) -> f32 {
        f32::from(self.chat_list.max_offset_for_scrollbar().y)
    }
    /// Scrolls down by `dy`; true once at the bottom.
    pub(crate) fn perf_scroll_by(&mut self, dy: f32) -> bool {
        let y = f32::from(self.chat_list.scroll_px_offset_for_scrollbar().y);
        let stuck = (y - self.perf_last_scroll.get()).abs() < 0.5;
        self.perf_last_scroll.set(y);
        self.chat_list.scroll_by(px(dy));
        stuck || self.chat_list.is_scrolled_to_end() == Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn msg(v: Value) -> ChatMessage {
        serde_json::from_value(v).expect("test message")
    }

    #[test]
    fn folds_consecutive_tools_and_interleaved_thoughts_without_grouping_messages() {
        let msgs = vec![
            msg(serde_json::json!({"id": "u1", "role": "user", "content": "hi"})),
            msg(serde_json::json!({"id": "t1", "role": "assistant", "toolName": "Read", "toolInput": {"file_path": "/a/b.rs"}, "content": ""})),
            msg(serde_json::json!({"id": "th", "role": "assistant", "isThinking": true, "content": "hmm"})),
            msg(serde_json::json!({"id": "t2", "role": "assistant", "toolName": "Edit", "toolInput": {"file_path": "/a/b.rs"}, "content": ""})),
            msg(serde_json::json!({"id": "a1", "role": "assistant", "content": "done"})),
            msg(serde_json::json!({"id": "a2", "role": "assistant", "content": "extra note"})),
        ];
        let visible: Vec<usize> = (0..msgs.len()).collect();
        let rows = fold_tool_runs(&msgs, &visible, false, false);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0], Row::Msg(0));
        assert!(matches!(&rows[1], Row::ToolRun { indices, is_tail: false } if indices.as_ref() == [1, 2, 3]));
        // Regular assistant messages remain ungrouped.
        assert_eq!(rows[2], Row::Msg(4));
        assert_eq!(rows[3], Row::Msg(5));
    }

    #[test]
    fn never_collapses_interactive_or_mockup_tools() {
        let msgs = vec![
            msg(serde_json::json!({"id": "t1", "role": "assistant", "toolName": "AskUserQuestion", "content": ""})),
            msg(serde_json::json!({"id": "t2", "role": "assistant", "toolName": "mcp__codiby-code__ui_mockup_write", "content": ""})),
            msg(serde_json::json!({"id": "t3", "role": "assistant", "toolName": "Agent", "content": ""})),
        ];
        let visible: Vec<usize> = (0..msgs.len()).collect();
        let rows = fold_tool_runs(&msgs, &visible, true, false);
        assert_eq!(rows, vec![Row::Msg(0), Row::Msg(1), Row::Msg(2)]);
    }

    #[test]
    fn live_single_tool_at_tail_shows_loader_run() {
        let msgs = vec![
            msg(serde_json::json!({"id": "u1", "role": "user", "content": "run tests"})),
            msg(serde_json::json!({"id": "t1", "role": "assistant", "toolName": "Bash", "toolInput": {"command": "cd /repo && cargo test 2>&1"}, "content": ""})),
        ];
        let visible = vec![0, 1];
        let live = fold_tool_runs(&msgs, &visible, true, false);
        assert!(matches!(&live[1], Row::ToolRun { indices, is_tail: true } if indices.as_ref() == [1]));
        let settled = fold_tool_runs(&msgs, &visible, false, false);
        assert_eq!(settled[1], Row::Msg(1));
        assert_eq!(tool_step_label(&msgs[1], true), "cargo test");
    }

    #[test]
    fn diff_splices_keeps_middle_rows_untouched_when_top_and_bottom_change() {
        // Simulates `Row::Older` changing at index 1 on the same frame as a new message at the tail.
        let old = vec![100, 1, 10, 11, 12, 13, 14, 200];
        let new = vec![100, 2, 10, 11, 12, 13, 14, 15, 200];
        let ops = diff_splices(&old, &new);
        assert_eq!(ops, vec![(7..7, 1), (1..2, 1)]);
        // Middle indices 2..7 (rows 10..14) are never touched, so scroll_anchor cannot jump to top.
        for (range, _) in &ops {
            for mid in 2..7 {
                assert!(!range.contains(&mid), "middle row {mid} should not be in {range:?}");
            }
        }
    }

    #[test]
    fn diff_splices_prepends_older_messages_without_wiping_existing_rows() {
        let old = vec![100, 1, 50, 51, 52, 200];
        let new = vec![100, 2, 47, 48, 49, 50, 51, 52, 200];
        let ops = diff_splices(&old, &new);
        assert_eq!(ops, vec![(1..2, 4)]);
        for (range, _) in &ops {
            for existing in 2..5 {
                assert!(!range.contains(&existing));
            }
        }
    }
}
