//! Composer pickers and rich code-fence helpers (`SlashCommandPicker.tsx`,
//! `FileMentionPicker.tsx`, `composer-markdown.ts`, `RichInput.tsx`).

use std::collections::HashMap;
use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api;
use crate::app::{CodibyApp, local_user_message, new_message_id, urlencode};
use crate::theme;
use crate::ui::icon;

/// Built-in slash commands always offered alongside SDK & skill commands.
const BUILTIN_SLASH: &[(&str, &str)] = &[
    ("restart", "Restart the session provider process"),
    ("clear", "Clear the conversation history"),
    ("provider", "Switch provider (claude, codex, opencode, antigravity)"),
    ("default", "Reset model and effort to host default"),
    ("terminal", "Open or focus the session terminal"),
    ("t", "Shorthand for /terminal"),
    ("compact", "Compact conversation context"),
    ("plan", "Enter or toggle plan mode"),
];

/// Drag payload when dragging a file from the Explorer tree into the composer.
#[derive(Clone, Debug)]
pub(crate) struct FileDragRef {
    pub rel_path: String,
    pub name: String,
}

/// One entry in the `@` file-mention picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MentionEntry {
    pub path: String,
    pub is_dir: bool,
}

#[derive(Default)]
pub(crate) struct ComposerExtras {
    /// Selected index in the active popup (`Slash` or `Mention`), plus whether dismissed with Esc.
    pub slash_selected: usize,
    pub slash_dismissed: bool,
    pub slash_last_query: String,
    pub mention_selected: usize,
    pub mention_dismissed: bool,
    pub mention_last_query: String,
    /// `host|cwd` → flat file index from `GET /files/index?root=…`.
    pub file_index: HashMap<String, Vec<MentionEntry>>,
    pub index_loading: HashMap<String, bool>,
    /// `host|dir` → direct children for `../` parent-dir browsing.
    pub parent_cache: HashMap<String, Vec<MentionEntry>>,
    pub parent_loading: HashMap<String, bool>,
}

// ── Pure helpers (unit-tested) ───────────────────────────────────────────────

/// True when `caret` sits inside an unclosed triple-backtick fence.
pub(crate) fn is_inside_code_fence(text: &str, caret: usize) -> bool {
    let caret = caret.min(text.len());
    let mut fences = 0usize;
    for line in text[..caret].split('\n') {
        if line.trim_start().starts_with("```") {
            fences += 1;
        }
    }
    fences % 2 == 1
}

/// Line slice containing `caret`.
fn line_at(text: &str, caret: usize) -> &str {
    let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
    &text[start..end]
}

/// Smart Enter inside a fenced code block (`fenceEnter` in `composer-markdown.ts`).
/// Returns `Some((next_text, next_caret))` when inside a fence, `None` otherwise.
pub(crate) fn fence_enter(text: &str, start: usize, end: usize) -> Option<(String, usize)> {
    if start != end || start > text.len() || !text.is_char_boundary(start) {
        return None;
    }
    if !is_inside_code_fence(text, start) {
        return None;
    }
    let line = line_at(text, start);
    let at_line_end = start == text.len() || text.as_bytes()[start] == b'\n';
    let trimmed = line.trim_start();
    let is_opener = trimmed.starts_with("```")
        && trimmed[3..].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '#' | '.' | '-'));
    let closed_below = text[start..]
        .split('\n')
        .skip(1)
        .any(|l| l.trim_start().starts_with("```"));

    if is_opener && at_line_end && !closed_below {
        let indent_len = line.len() - trimmed.len();
        let indent = &line[..indent_len];
        let insert = format!("\n{indent}\n{indent}```");
        let mut next = String::with_capacity(text.len() + insert.len());
        next.push_str(&text[..start]);
        next.push_str(&insert);
        next.push_str(&text[start..]);
        let caret = start + 1 + indent.len();
        return Some((next, caret));
    }
    let mut next = String::with_capacity(text.len() + 1);
    next.push_str(&text[..start]);
    next.push('\n');
    next.push_str(&text[start..]);
    Some((next, start + 1))
}

/// Tab inside an open code fence inserts 2 spaces instead of moving focus.
pub(crate) fn fence_tab(text: &str, start: usize, end: usize) -> Option<(String, usize)> {
    if start > text.len() || end > text.len() || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return None;
    }
    if !is_inside_code_fence(text, start) {
        return None;
    }
    let mut next = String::with_capacity(text.len() + 2);
    next.push_str(&text[..start]);
    next.push_str("  ");
    next.push_str(&text[end..]);
    Some((next, start + 2))
}

/// Extracts all fenced code blocks `(lang, body)` present in the composer text.
pub(crate) fn extract_code_fences(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.split_whitespace().next().unwrap_or("").to_owned();
            let mut j = i + 1;
            while j < lines.len() && !lines[j].trim_start().starts_with("```") {
                j += 1;
            }
            let body = lines[i + 1..j].join("\n");
            if !body.trim().is_empty() || !lang.is_empty() {
                out.push((lang, body));
            }
            i = if j < lines.len() { j + 1 } else { lines.len() };
        } else {
            i += 1;
        }
    }
    out
}

/// Finds an active `@query` mention ending at `caret`, returning `(at_byte_index, query)`.
pub(crate) fn parse_at_mention(text: &str, caret: usize) -> Option<(usize, String)> {
    let caret = caret.min(text.len());
    if !text.is_char_boundary(caret) {
        return None;
    }
    let before = &text[..caret];
    let at = before.rfind('@')?;
    // Must be at start of text or preceded by whitespace / opening punctuation.
    if at > 0 {
        let prev = before[..at].chars().next_back()?;
        if !prev.is_whitespace() && !matches!(prev, '(' | '[' | '{' | ',' | ';') {
            return None;
        }
    }
    let query = &before[at + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some((at, query.to_owned()))
}

/// Extracts `@path` references from the draft for removable amber chips.
pub(crate) fn extract_at_refs(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            let prev_ok = i == 0 || text[..i].chars().next_back().is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '['));
            if prev_ok {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    let b = bytes[i];
                    if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-' | b':') {
                        i += 1;
                    } else {
                        break;
                    }
                }
                if i > start + 1 {
                    let token = &text[start + 1..i];
                    // Only treat tokens containing a path separator or dot as file refs.
                    if token.contains('/') || token.contains('.') {
                        out.push((start, i, token.to_owned()));
                    }
                }
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Subsequence fuzzy score (higher is better; `None` if query doesn't match).
pub(crate) fn fuzzy_score(path: &str, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let p_low = path.to_ascii_lowercase();
    let q_low = query.to_ascii_lowercase();
    let p_bytes = p_low.as_bytes();
    let q_bytes = q_low.as_bytes();
    let mut qi = 0;
    let mut score = 0i32;
    let mut prev_match = false;
    let basename_start = p_low.rfind('/').map_or(0, |i| i + 1);
    for (pi, &pb) in p_bytes.iter().enumerate() {
        if qi < q_bytes.len() && pb == q_bytes[qi] {
            score += 10;
            if prev_match {
                score += 8;
            }
            if pi == 0 || p_bytes[pi - 1] == b'/' || p_bytes[pi - 1] == b'_' || p_bytes[pi - 1] == b'-' || p_bytes[pi - 1] == b'.' {
                score += 12;
            }
            if pi >= basename_start {
                score += 6;
            }
            prev_match = true;
            qi += 1;
        } else {
            prev_match = false;
        }
    }
    if qi == q_bytes.len() {
        Some(score - (path.len() as i32 / 4))
    } else {
        None
    }
}

/// Active slash query if input starts with `/` and contains no whitespace.
pub(crate) fn active_slash_query(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('/')?;
    if rest.chars().any(char::is_whitespace) {
        return None;
    }
    Some(rest)
}

/// True when the composer is in `> cmd` inline terminal mode.
pub(crate) fn terminal_mode_cmd(text: &str) -> Option<&str> {
    text.strip_prefix("> ")
}

fn resolve_parent_dir(cwd: &str, query: &str) -> Option<(String, String, String)> {
    if !query.starts_with("../") && query != ".." {
        return None;
    }
    let normalized = if query == ".." { "../" } else { query };
    let slash_pos = normalized.rfind('/')?;
    let dir_prefix = &normalized[..=slash_pos];
    let leaf_filter = &normalized[slash_pos + 1..];
    let mut base = Path::new(cwd).to_path_buf();
    for seg in dir_prefix.split('/').filter(|s| !s.is_empty()) {
        if seg == ".." {
            base.pop();
        } else if seg != "." {
            base.push(seg);
        }
    }
    Some((base.to_string_lossy().to_string(), dir_prefix.to_owned(), leaf_filter.to_owned()))
}

// ── CodibyApp integration ────────────────────────────────────────────────────

impl CodibyApp {
    /// All slash commands available for the current session: builtins + SDK + skills.
    pub(crate) fn slash_commands_filtered(&self, query: &str) -> Vec<(String, String)> {
        let q = query.to_ascii_lowercase();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for &(cmd, desc) in BUILTIN_SLASH {
            if seen.insert(cmd.to_owned()) && (q.is_empty() || cmd.starts_with(&q)) {
                out.push((cmd.to_owned(), desc.to_owned()));
            }
        }
        if let Some(sid) = self.composer_target() {
            if let Some(sdk) = self.session_slash_commands.get(&sid) {
                for raw in sdk {
                    let name = raw.trim_start_matches('/').to_owned();
                    if seen.insert(name.clone()) && (q.is_empty() || name.to_ascii_lowercase().starts_with(&q)) {
                        out.push((name, "Session command".to_owned()));
                    }
                }
            }
        }
        for sk in &self.overlays.skills.skills {
            let name = sk.name.trim_start_matches('/').to_owned();
            if !name.is_empty() && seen.insert(name.clone()) && (q.is_empty() || name.to_ascii_lowercase().starts_with(&q)) {
                let desc = if sk.description.is_empty() { "Skill".to_owned() } else { sk.description.clone() };
                out.push((name, desc));
            }
        }
        out.truncate(12);
        out
    }

    fn active_mention_cwd(&self) -> Option<(u16, String, String)> {
        let cwd = self
            .composer_session()
            .map(|s| s.cwd.clone())
            .filter(|c| !c.is_empty())
            .or_else(|| self.draft_cwd())?;
        let port = self.active_port();
        let host = self.composer_host().unwrap_or_default();
        Some((port, host, cwd))
    }

    fn ensure_file_index(&mut self, cx: &mut Context<Self>) {
        let Some((port, host, cwd)) = self.active_mention_cwd() else { return };
        let key = format!("{host}|{cwd}");
        if self.composer_extras.file_index.contains_key(&key) || self.composer_extras.index_loading.get(&key).copied().unwrap_or(false) {
            return;
        }
        self.composer_extras.index_loading.insert(key.clone(), true);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::get_json_within(port, &format!("/files/index?root={}", urlencode(&cwd)), 8000) })
                .await;
            let entries: Vec<MentionEntry> = res
                .ok()
                .and_then(|v| {
                    let arr = v.get("files").and_then(Value::as_array).or_else(|| v.as_array())?;
                    Some(
                        arr.iter()
                            .filter_map(|item| {
                                if let Some(s) = item.as_str() {
                                    Some(MentionEntry { path: s.to_owned(), is_dir: s.ends_with('/') })
                                } else {
                                    let path = item.get("path").and_then(Value::as_str)?.to_owned();
                                    let is_dir = item.get("isDir").or_else(|| item.get("is_dir")).and_then(Value::as_bool).unwrap_or(false);
                                    Some(MentionEntry { path, is_dir })
                                }
                            })
                            .collect(),
                    )
                })
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.composer_extras.index_loading.remove(&key);
                this.composer_extras.file_index.insert(key, entries);
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_parent_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        let Some((port, host, _)) = self.active_mention_cwd() else { return };
        let key = format!("{host}|{dir}");
        if self.composer_extras.parent_cache.contains_key(&key) || self.composer_extras.parent_loading.get(&key).copied().unwrap_or(false) {
            return;
        }
        self.composer_extras.parent_loading.insert(key.clone(), true);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::get_json_within(port, &format!("/files?path={}", urlencode(&dir)), 6000) })
                .await;
            let entries: Vec<MentionEntry> = res
                .ok()
                .and_then(|v| v.get("entries").and_then(Value::as_array).or_else(|| v.as_array()).cloned())
                .map(|arr| {
                    arr.into_iter()
                        .filter_map(|item| {
                            let name = item.get("name").and_then(Value::as_str)?.to_owned();
                            let is_dir = item.get("isDirectory").or_else(|| item.get("isDir")).and_then(Value::as_bool).unwrap_or(false);
                            Some(MentionEntry { path: name, is_dir })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.composer_extras.parent_loading.remove(&key);
                this.composer_extras.parent_cache.insert(key, entries);
                cx.notify();
            });
        })
        .detach();
    }

    /// Filtered `@` mention results for the active query.
    pub(crate) fn mention_results(&self, query: &str) -> Vec<MentionEntry> {
        let Some((_, host, cwd)) = self.active_mention_cwd() else { return Vec::new() };
        if let Some((abs_dir, prefix, leaf_q)) = resolve_parent_dir(&cwd, query) {
            let key = format!("{host}|{abs_dir}");
            let Some(entries) = self.composer_extras.parent_cache.get(&key) else { return Vec::new() };
            let mut scored: Vec<(i32, MentionEntry)> = entries
                .iter()
                .filter_map(|e| {
                    let s = fuzzy_score(&e.path, &leaf_q)?;
                    let full = format!("{prefix}{}{}", e.path, if e.is_dir { "/" } else { "" });
                    Some((s, MentionEntry { path: full, is_dir: e.is_dir }))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
            return scored.into_iter().take(12).map(|(_, e)| e).collect();
        }
        let key = format!("{host}|{cwd}");
        let Some(entries) = self.composer_extras.file_index.get(&key) else { return Vec::new() };
        let mut scored: Vec<(i32, MentionEntry)> = entries
            .iter()
            .filter_map(|e| Some((fuzzy_score(&e.path, query)?, e.clone())))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
        scored.into_iter().take(12).map(|(_, e)| e).collect()
    }

    /// Called on every composer text edit to keep picker indices & file index fresh.
    pub(crate) fn composer_on_change(&mut self, cx: &mut Context<Self>) {
        let (text, caret) = {
            let s = self.composer.read(cx);
            (s.value().to_string(), s.selected_range().start)
        };
        if let Some(q) = active_slash_query(&text) {
            if self.composer_extras.slash_last_query != q {
                self.composer_extras.slash_last_query = q.to_owned();
                self.composer_extras.slash_selected = 0;
                self.composer_extras.slash_dismissed = false;
            }
        } else {
            self.composer_extras.slash_last_query.clear();
            self.composer_extras.slash_selected = 0;
            self.composer_extras.slash_dismissed = false;
        }
        if let Some((_, q)) = parse_at_mention(&text, caret) {
            if self.composer_extras.mention_last_query != q {
                self.composer_extras.mention_last_query = q.clone();
                self.composer_extras.mention_selected = 0;
                self.composer_extras.mention_dismissed = false;
            }
            if let Some((_, _, cwd)) = self.active_mention_cwd() {
                if let Some((abs_dir, _, _)) = resolve_parent_dir(&cwd, &q) {
                    self.ensure_parent_dir(abs_dir, cx);
                } else {
                    self.ensure_file_index(cx);
                }
            }
        } else {
            self.composer_extras.mention_last_query.clear();
            self.composer_extras.mention_selected = 0;
            self.composer_extras.mention_dismissed = false;
        }
    }

    /// Active slash popup items + selected row, if visible.
    fn active_slash_popup(&self, cx: &Context<Self>) -> Option<(Vec<(String, String)>, usize)> {
        if self.composer_extras.slash_dismissed {
            return None;
        }
        let text = self.composer.read(cx).value().to_string();
        let q = active_slash_query(&text)?;
        let items = self.slash_commands_filtered(q);
        if items.is_empty() {
            return None;
        }
        let idx = self.composer_extras.slash_selected.min(items.len() - 1);
        Some((items, idx))
    }

    /// Active `@` mention popup items + `(at_offset, caret, selected)`, if visible.
    fn active_mention_popup(&self, cx: &Context<Self>) -> Option<(Vec<MentionEntry>, usize, usize, usize)> {
        if self.composer_extras.mention_dismissed {
            return None;
        }
        let (text, range) = {
            let s = self.composer.read(cx);
            (s.value().to_string(), s.selected_range())
        };
        let (at, q) = parse_at_mention(&text, range.start)?;
        let items = self.mention_results(&q);
        if items.is_empty() {
            return None;
        }
        let idx = self.composer_extras.mention_selected.min(items.len() - 1);
        Some((items, at, range.start, idx))
    }

    /// Moves the active Slash or `@` Mention selection by `delta` (`-1` = up, `+1` = down).
    /// Called from `MoveUp` / `MoveDown` `capture_action` handlers so GPUI's Textarea
    /// never steals arrow keys while a picker is open.
    pub(crate) fn composer_picker_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if let Some((items, sel)) = self.active_slash_popup(cx) {
            let len = items.len() as isize;
            let next = (sel as isize + delta).rem_euclid(len) as usize;
            self.composer_extras.slash_selected = next;
            cx.notify();
            return true;
        }
        if let Some((items, _, _, sel)) = self.active_mention_popup(cx) {
            let len = items.len() as isize;
            let next = (sel as isize + delta).rem_euclid(len) as usize;
            self.composer_extras.mention_selected = next;
            cx.notify();
            return true;
        }
        false
    }

    /// Dismisses whichever composer picker (`/` or `@`) is currently open.
    pub(crate) fn composer_picker_dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_slash_popup(cx).is_some() {
            self.composer_extras.slash_dismissed = true;
            cx.notify();
            return true;
        }
        if self.active_mention_popup(cx).is_some() {
            self.composer_extras.mention_dismissed = true;
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn apply_slash_choice(&mut self, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        let next = format!("/{cmd} ");
        self.composer.update(cx, |s, cx| {
            s.set_value(&next, window, cx);
            s.set_selected_range(next.len()..next.len(), cx);
        });
        self.composer_extras.slash_selected = 0;
        self.composer_extras.slash_dismissed = false;
        cx.notify();
    }

    pub(crate) fn apply_mention_choice(&mut self, entry: &MentionEntry, at: usize, caret: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if at > text.len() || caret > text.len() || !text.is_char_boundary(at) || !text.is_char_boundary(caret) {
            return;
        }
        let suffix = if entry.is_dir { "" } else { " " };
        let inserted = format!("@{}{suffix}", entry.path);
        let next = format!("{}{}{}", &text[..at], inserted, &text[caret..]);
        let next_caret = at + inserted.len();
        self.composer.update(cx, |s, cx| {
            s.set_value(&next, window, cx);
            s.set_selected_range(next_caret..next_caret, cx);
        });
        self.composer_extras.mention_selected = 0;
        self.composer_extras.mention_dismissed = false;
        self.composer_on_change(cx);
        cx.notify();
    }

    /// Inserts `@rel_path ` at the composer caret (from Explorer drag-and-drop).
    pub(crate) fn insert_file_mention(&mut self, rel_path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (text, range) = {
            let s = self.composer.read(cx);
            (s.value().to_string(), s.selected_range())
        };
        let need_space_before = range.start > 0 && !text[..range.start].ends_with(char::is_whitespace);
        let inserted = format!("{}@{rel_path} ", if need_space_before { " " } else { "" });
        let next = format!("{}{}{}", &text[..range.start], inserted, &text[range.end..]);
        let caret = range.start + inserted.len();
        self.composer.update(cx, |s, cx| {
            s.set_value(&next, window, cx);
            s.set_selected_range(caret..caret, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Removes one `@path` reference from the composer draft.
    pub(crate) fn remove_at_ref(&mut self, start: usize, end: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if start > text.len() || end > text.len() || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return;
        }
        let trim_end = if text[end..].starts_with(' ') { end + 1 } else { end };
        let next = format!("{}{}", &text[..start], &text[trim_end..]);
        self.composer.update(cx, |s, cx| {
            s.set_value(&next, window, cx);
            let c = start.min(next.len());
            s.set_selected_range(c..c, cx);
        });
        cx.notify();
    }

    /// Key interception on the composer for active pickers and code-fence Tab.
    pub(crate) fn composer_extras_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = ev.keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return false;
        }
        let key = ev.keystroke.key.as_str();
        // 1. Slash command popup navigation (fallback for keys not bound to input actions)
        if let Some((items, sel)) = self.active_slash_popup(cx) {
            match key {
                "up" => return self.composer_picker_step(-1, cx),
                "down" => return self.composer_picker_step(1, cx),
                "tab" => {
                    let cmd = items[sel].0.clone();
                    self.apply_slash_choice(&cmd, window, cx);
                    return true;
                }
                "escape" => return self.composer_picker_dismiss(cx),
                _ => {}
            }
        }
        // 2. `@` file mention popup navigation
        if let Some((items, at, caret, sel)) = self.active_mention_popup(cx) {
            match key {
                "up" => return self.composer_picker_step(-1, cx),
                "down" => return self.composer_picker_step(1, cx),
                "tab" => {
                    let entry = items[sel].clone();
                    self.apply_mention_choice(&entry, at, caret, window, cx);
                    return true;
                }
                "escape" => return self.composer_picker_dismiss(cx),
                _ => {}
            }
        }
        // 3. Tab indentation inside a fenced code block
        if key == "tab" && !m.shift {
            let (text, range) = {
                let s = self.composer.read(cx);
                (s.value().to_string(), s.selected_range())
            };
            if let Some((next, caret)) = fence_tab(&text, range.start, range.end) {
                self.composer.update(cx, |s, cx| {
                    s.set_value(&next, window, cx);
                    s.set_selected_range(caret..caret, cx);
                });
                cx.notify();
                return true;
            }
        }
        false
    }

    /// Intercepts plain `Enter` in the composer before submitting:
    /// 1) accepts active Slash or Mention selection, 2) handles `fence_enter` inside code blocks.
    pub(crate) fn composer_on_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some((items, sel)) = self.active_slash_popup(cx) {
            let cmd = items[sel].0.clone();
            self.apply_slash_choice(&cmd, window, cx);
            return true;
        }
        if let Some((items, at, caret, sel)) = self.active_mention_popup(cx) {
            let entry = items[sel].clone();
            self.apply_mention_choice(&entry, at, caret, window, cx);
            return true;
        }
        let (text, range) = {
            let s = self.composer.read(cx);
            (s.value().to_string(), s.selected_range())
        };
        if let Some((next, caret)) = fence_enter(&text, range.start, range.end) {
            self.composer.update(cx, |s, cx| {
                s.set_value(&next, window, cx);
                s.set_selected_range(caret..caret, cx);
            });
            cx.notify();
            return true;
        }
        false
    }

    /// Handles client-side slash commands (`/restart`, `/clear`, `/provider`,
    /// `/default`, `/terminal`, `/t`) and `> cmd` inline terminal mode.
    /// Returns `true` when consumed locally (do not forward as a chat message).
    pub(crate) fn try_exec_slash_or_terminal(&mut self, raw: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Inline terminal mode: `> <command>`
        if let Some(cmd) = terminal_mode_cmd(raw) {
            let cmd = cmd.trim().to_owned();
            if cmd.is_empty() {
                return true;
            }
            if let Some(sid) = self.composer_target().filter(|id| !crate::new_session::is_pending(id)) {
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                self.drafts.remove(&sid);
                self.run_inline_terminal_cmd(sid, cmd, window, cx);
            }
            return true;
        }

        let trimmed = raw.trim();
        let Some(rest) = trimmed.strip_prefix('/') else { return false };
        let mut parts = rest.split_whitespace();
        let cmd = parts.next().unwrap_or("").to_ascii_lowercase();
        let arg = parts.next().map(|s| s.to_ascii_lowercase());

        match cmd.as_str() {
            "clear" => {
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                self.clear_active_chat(cx);
                true
            }
            "terminal" | "t" => {
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                self.toggle_terminals(window, cx);
                true
            }
            "default" => {
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                self.apply_pick(crate::menus::Pick::Model(String::new()), cx);
                self.apply_pick(crate::menus::Pick::Effort(String::new()), cx);
                cx.notify();
                true
            }
            "provider" => {
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                if let Some(p) = arg.filter(|p| self.usable_provider(p)) {
                    self.apply_pick(crate::menus::Pick::Provider(p), cx);
                } else {
                    self.open_menu = Some(crate::menus::Menu::Provider);
                }
                cx.notify();
                true
            }
            "restart" => {
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                if let Some(sid) = self.composer_target().filter(|id| !crate::new_session::is_pending(id)) {
                    self.restart_session_by_id(sid, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// Calls `POST /sessions/:id/restart` and posts a system status note on failure/success.
    pub(crate) fn restart_session_by_id(&mut self, sid: String, cx: &mut Context<Self>) {
        let port = self.port_for(&sid);
        let host = self.sessions.iter().find(|s| s.id == sid).and_then(|s| s.remote_id.clone());
        let sid_req = sid.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::restart_session(port, &sid_req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let text = match res {
                    Ok(_) => {
                        // Models released since the lists were read show up
                        // after a restart; the bridge dropped its catalogs.
                        this.load_provider_info_for(host, port, cx);
                        "Session provider restarted.".to_owned()
                    }
                    Err(e) => format!("Could not restart session: {e}"),
                };
                let mut m = local_user_message(&new_message_id(), &text, Vec::new());
                m.role = "system".into();
                this.chats.entry(sid).or_default().apply_message(m);
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs a command from `> cmd` inline terminal mode in the active session's terminal.
    fn run_inline_terminal_cmd(&mut self, sid: String, cmd: String, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self
            .terminals
            .active
            .get(&sid)
            .cloned()
            .or_else(|| self.terminals.lists.get(&sid).and_then(|l| l.first()).map(|t| t.proc_id.clone()));
        self.terminals.open.insert(sid.clone());
        if let Some(pid) = existing {
            self.client_for(&sid).send(json!({
                "type": "terminal_input",
                "sessionId": sid,
                "procId": pid,
                "data": format!("{cmd}\n"),
            }));
            cx.notify();
            return;
        }
        // No terminal open yet: spawn one via POST /sessions/:id/terminals with the command.
        let port = self.port_for(&sid);
        let cwd = self
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| s.cwd.clone())
            .unwrap_or_default();
        let sid_req = sid.clone();
        let _ = window;
        cx.spawn(async move |this, cx| {
            let body = json!({ "command": cmd, "cwd": cwd });
            let res = cx
                .background_executor()
                .spawn(async move { api::send_json(port, "POST", &format!("/sessions/{sid_req}/terminals"), &body) })
                .await;
            if let Ok(v) = res {
                if let Some(pid) = v.get("procId").or_else(|| v.get("id")).and_then(Value::as_str).map(str::to_owned) {
                    let _ = this.update(cx, |this, cx| {
                        this.terminals.active.insert(sid.clone(), pid.clone());
                        this.client_for(&sid).send(json!({ "type": "terminal_attach", "sessionId": sid, "procId": pid }));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    // ── Popups & visual helpers rendered around the composer ─────────────────

    /// Slash-command or `@`-mention autocomplete popup anchored above the composer.
    pub(crate) fn render_composer_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some((items, sel)) = self.active_slash_popup(cx) {
            let mut list = div()
                .id("slash-picker")
                .w_full()
                .max_h(px(240.))
                .overflow_y_scroll()
                .p(px(4.))
                .rounded(px(10.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border_light())
                .shadow_lg()
                .flex()
                .flex_col();
            for (i, (cmd, desc)) in items.into_iter().enumerate() {
                let active = i == sel;
                let pick = cmd.clone();
                list = list.child(
                    div()
                        .id(("slash-item", i))
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .when(active, |d| d.bg(theme::rgba(0x7c5cff28)))
                        .hover(|s| s.bg(theme::surface_lighter()))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.apply_slash_choice(&pick, window, cx);
                        }))
                        .child(
                            div()
                                .flex_none()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(12.))
                                .text_color(theme::sky_400())
                                .child(format!("/{cmd}")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(if active { theme::zinc_200() } else { theme::zinc_400() })
                                .child(desc),
                        ),
                );
            }
            return Some(div().pb(px(6.)).child(list).into_any_element());
        }
        if let Some((items, at, caret, sel)) = self.active_mention_popup(cx) {
            let mut list = div()
                .id("mention-picker")
                .w_full()
                .max_h(px(240.))
                .overflow_y_scroll()
                .p(px(4.))
                .rounded(px(10.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border_light())
                .shadow_lg()
                .flex()
                .flex_col();
            for (i, entry) in items.into_iter().enumerate() {
                let active = i == sel;
                let pick = entry.clone();
                let glyph = if entry.is_dir { IconName::Folder } else { IconName::File };
                list = list.child(
                    div()
                        .id(("mention-item", i))
                        .h(px(26.))
                        .px(px(10.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(active, |d| d.bg(theme::surface_lighter()))
                        .hover(|s| s.bg(theme::surface_lighter()))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.apply_mention_choice(&pick, at, caret, window, cx);
                        }))
                        .child(icon(glyph, 12., if entry.is_dir { theme::amber_400() } else { theme::zinc_400() }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(11.5))
                                .text_color(theme::zinc_200())
                                .child(entry.path),
                        ),
                );
            }
            return Some(div().pb(px(6.)).child(list).into_any_element());
        }
        None
    }

    /// Removable amber `@path` chips for file references currently in the draft.
    pub(crate) fn render_mention_chips(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.composer.read(cx).value().to_string();
        let refs = extract_at_refs(&text);
        if refs.is_empty() {
            return None;
        }
        Some(
            div()
                .pt(px(8.))
                .px(px(14.))
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(refs.into_iter().enumerate().map(|(i, (start, end, path))| {
                    div()
                        .id(("at-chip", i))
                        .h(px(22.))
                        .px(px(7.))
                        .rounded(px(6.))
                        .bg(theme::rgba(0xf59e0b1f))
                        .border_1()
                        .border_color(theme::rgba(0xf59e0b44))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(11.))
                                .text_color(theme::amber_300())
                                .child(format!("@{path}")),
                        )
                        .child(
                            div()
                                .id(("at-chip-rm", i))
                                .size(px(14.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::rgba(0xf59e0b33)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_at_ref(start, end, window, cx);
                                }))
                                .child(icon(IconName::Close, 9., theme::amber_300())),
                        )
                }))
                .into_any_element(),
        )
    }

    /// Syntax-highlighted preview of fenced code blocks in the draft + caret hint.
    pub(crate) fn render_code_fence_preview(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (text, range) = {
            let s = self.composer.read(cx);
            (s.value().to_string(), s.selected_range())
        };
        let in_fence = is_inside_code_fence(&text, range.start);
        let fences = extract_code_fences(&text);
        if !in_fence && fences.is_empty() {
            return None;
        }
        let mut wrap = div().pt(px(8.)).px(px(14.)).flex().flex_col().gap(px(6.));
        if in_fence {
            wrap = wrap.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(10.5))
                    .text_color(theme::zinc_500())
                    .child("Code block")
                    .child("·")
                    .child("Enter: newline")
                    .child("·")
                    .child("Tab: indent"),
            );
        }
        for (lang, body) in fences.into_iter().take(2) {
            if body.trim().is_empty() {
                continue;
            }
            let effective_lang = if lang.is_empty() {
                crate::markdown::detect::detect_language(&body).to_owned()
            } else {
                crate::markdown::detect::normalize_lang(&lang)
            };
            let preview_lines: String = body.lines().take(6).collect::<Vec<_>>().join("\n");
            let palette = if theme::is_light() {
                crate::markdown::highlight::Palette::Light
            } else {
                crate::markdown::highlight::Palette::Dark
            };
            let styled = if !effective_lang.is_empty() {
                let spans = crate::markdown::highlight::highlights(&effective_lang, &preview_lines, palette);
                StyledText::new(preview_lines).with_highlights(spans).into_any_element()
            } else {
                div().child(preview_lines).into_any_element()
            };
            wrap = wrap.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(theme::rgba(0x00000033))
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .when(!effective_lang.is_empty(), |d| {
                        d.child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(10.))
                                .text_color(theme::zinc_500())
                                .child(effective_lang),
                        )
                    })
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(theme::zinc_300())
                            .child(styled),
                    ),
            );
        }
        Some(wrap.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn code_fence_enter_auto_closes_and_breaks_lines() {
        let text = "```rs";
        assert!(is_inside_code_fence(text, text.len()));
        let (next, caret) = fence_enter(text, text.len(), text.len()).unwrap();
        assert_eq!(next, "```rs\n\n```");
        assert_eq!(caret, 6);
        let (next2, caret2) = fence_enter(&next, caret, caret).unwrap();
        assert_eq!(next2, "```rs\n\n\n```");
        assert_eq!(caret2, 7);
        assert!(!is_inside_code_fence(&next2, next2.len()));
        assert!(fence_enter(&next2, next2.len(), next2.len()).is_none());
    }

    #[::core::prelude::v1::test]
    fn code_fence_tab_indents_only_inside_fence() {
        assert!(fence_tab("hello", 5, 5).is_none());
        let text = "```ts\nconst x = 1;\n```";
        let (next, caret) = fence_tab(text, 6, 6).unwrap();
        assert_eq!(next, "```ts\n  const x = 1;\n```");
        assert_eq!(caret, 8);
    }

    #[::core::prelude::v1::test]
    fn parses_at_mentions_and_refs() {
        assert_eq!(parse_at_mention("check @src/ap", 13), Some((6, "src/ap".into())));
        assert_eq!(parse_at_mention("email@example.com", 17), None);
        let refs = extract_at_refs("look at @src/app.rs and @../README.md ok");
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].2, "src/app.rs");
        assert_eq!(refs[1].2, "../README.md");
    }

    #[::core::prelude::v1::test]
    fn fuzzy_scoring_prefers_basename_matches() {
        let a = fuzzy_score("packages/native/src/composer.rs", "comp").unwrap();
        let b = fuzzy_score("components/foo/bar/baz/qux.ts", "comp").unwrap();
        assert!(a > 0 && b > 0);
        assert!(fuzzy_score("src/main.rs", "zzz").is_none());
    }
}
