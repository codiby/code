//! Arc-style Spaces for Codiby Code: each project section is a tinted Space
//! with its own ambient chrome, Pinned vs. Today split, live cross-Space
//! activity badges, quick Space switcher rail, and the Inbox as the first Space.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::{self, SessionInfo};
use crate::app::CodibyApp;
use crate::model::NavView;
use crate::theme;
use crate::tree::{HUB_KEY, FolderHost, Node, Project, Section};
use crate::ui::icon;
use crate::views::activity::Dot;

/// Persistence keys stored in `~/.codiby/native-layout.json`.
const K_ACTIVE_SPACE: &str = "activeSpace";
const K_SPACE_TINT_PREFIX: &str = "spaceTint:";
const K_SPLIT_GROUPS: &str = "splitGroups";
const SPACE_ALL_KEY: &str = "__all__";

/// Maximum number of chats that can be grouped into a single Dia-style split pill.
pub(crate) const MAX_SPLIT_CHATS: usize = 3;

/// Available Arc Space tint swatches: (id, label, accent hex).
pub(crate) const SWATCHES: &[(&str, &str, u32)] = &[
    ("violet", "Violet", 0x8b7cf6),
    ("emerald", "Emerald", 0x10b981),
    ("amber", "Amber", 0xf59e0b),
    ("rose", "Rose", 0xf43f5e),
    ("sky", "Sky", 0x38bdf8),
    ("red", "Crimson", 0xf87171),
    ("slate", "Slate", 0x94a3b8),
];

/// Computed visual palette for the active Space's shell and sidebar.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpacePalette {
    pub accent_hex: u32,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub accent_border: Rgba,
    pub shell_bg: Rgba,
    /// Diagonal gradient stops for the outer spatial shell.
    pub shell_bg_1: Rgba,
    pub shell_bg_2: Rgba,
    pub shell_border: Rgba,
    pub tile_bg: Rgba,
    pub tile_hover: Rgba,
    pub row_hover: Rgba,
    pub row_active: Rgba,
    pub divider: Rgba,
    pub is_tinted: bool,
}

/// Cross-Space activity indicator shown on each Space pill in the switcher rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SpaceActivity {
    None,
    Working,
    Attention,
}

/// Undo state for Arc's "Clear" button on idle Today sessions.
#[derive(Clone, Debug)]
pub(crate) struct ClearToast {
    pub space_name: String,
    pub entries: Vec<(String, u16)>,
    pub generation: u64,
}

/// Right-click context menu on a sidebar session row.
#[derive(Clone, Debug)]
pub(crate) struct SessionMenu {
    pub session_id: String,
    pub pos: Point<Pixels>,
}

/// Active inline rename input for a sidebar session row.
pub(crate) struct SessionRename {
    pub session_id: String,
    pub input: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Default)]
pub(crate) struct SpacesState {
    /// `None` = the Inbox; `Some(key)` = focused on a single Space (`Section::key`).
    pub active: Option<String>,
    /// Space Tint customizer popover open (from the Space header `•••` button).
    pub tint_popover: bool,
    /// Titlebar Space switcher dropdown open.
    pub switcher_open: bool,
    /// Right-click context menu on a sidebar session row.
    pub session_menu: Option<SessionMenu>,
    /// Inline rename state for a sidebar session row.
    pub renaming: Option<SessionRename>,
    /// Dia-style grouped split chats (each group holds 2–3 session IDs, with
    /// index 0 acting as the anchor position in the sidebar).
    pub split_groups: Vec<Vec<String>>,
    /// Last active session remembered per Space key (`__all__` for the Inbox).
    pub last_session: HashMap<String, String>,
    /// Undo toast after clicking "Clear" on Today sessions.
    pub clear_toast: Option<ClearToast>,
    toast_gen: u64,
    /// The pointer is on a split pane's drag grip: the pane header must not
    /// start a window move, or it would swallow the drag.
    pub split_grip_hover: bool,
    /// Whether the Inbox's "older, untouched for a day or more" fold is expanded.
    pub inbox_older_open: bool,
}

/// A split pane being dragged by its grip to a new position.
#[derive(Clone)]
pub(crate) struct SplitPaneDrag {
    pub id: String,
    pub title: String,
}

/// Normalizes a project color name from `prefs.projects` or a custom swatch id.
pub(crate) fn normalize_swatch(color: Option<&str>) -> Option<&'static str> {
    match color? {
        "violet" | "purple" | "indigo" => Some("violet"),
        "emerald" | "green" | "teal" => Some("emerald"),
        "amber" | "yellow" | "orange" => Some("amber"),
        "rose" | "pink" => Some("rose"),
        "sky" | "blue" | "cyan" => Some("sky"),
        "red" | "crimson" => Some("red"),
        "slate" | "gray" | "zinc" => Some("slate"),
        _ => None,
    }
}

/// Linearly blends `base` toward `tint` by `t` (`0.0..=1.0`).
fn blend_rgb(base: u32, tint: u32, t: f32) -> Rgba {
    let ch = |hex: u32, shift: u32| ((hex >> shift) & 0xff) as f32 / 255.;
    let mix = |a: f32, b: f32| a + (b - a) * t.clamp(0., 1.);
    Rgba {
        r: mix(ch(base, 16), ch(tint, 16)),
        g: mix(ch(base, 8), ch(tint, 8)),
        b: mix(ch(base, 0), ch(tint, 0)),
        a: 1.0,
    }
}

/// Builds the full ambient shell palette for a swatch id (or `None` for the neutral Inbox).
pub(crate) fn palette_for(swatch: Option<&str>) -> SpacePalette {
    let light = theme::is_light();
    let norm = normalize_swatch(swatch);
    let accent_hex = norm
        .and_then(|id| SWATCHES.iter().find(|(k, _, _)| *k == id).map(|(_, _, h)| *h))
        .unwrap_or(0x8b7cf6);
    let accent = gpui_kit::rgb(accent_hex);

    let (bg1, bg2, glow1_hex, glow1_a, glow2_hex, glow2_a, is_tinted) = match (norm, light) {
        (Some("violet"), false) => (0x1e1638, 0x0e0f17, 0x8b7cf6, 0.34, 0x38bdf8, 0.12, true),
        (Some("emerald"), false) => (0x0d2821, 0x0c1314, 0x10b981, 0.30, 0x38bdf8, 0.11, true),
        (Some("amber"), false) => (0x2c1e10, 0x131110, 0xf59e0b, 0.28, 0xfb7185, 0.11, true),
        (Some("rose"), false) => (0x2e1420, 0x131015, 0xf43f5e, 0.28, 0xa855f7, 0.12, true),
        (Some("sky"), false) => (0x0f253a, 0x0d1218, 0x0ea5e9, 0.32, 0x6366f1, 0.14, true),
        (Some("red"), false) => (0x2e1416, 0x131012, 0xf87171, 0.28, 0xf59e0b, 0.10, true),
        (Some("slate"), false) => (0x1d2029, 0x0f1015, 0x94a3b8, 0.22, 0x64748b, 0.09, true),
        (Some("violet"), true) => (0xe0daf8, 0xedeaf6, 0x7c5cff, 0.24, 0xffffff, 0.45, true),
        (Some("emerald"), true) => (0xd0efe4, 0xe8f2ee, 0x10b981, 0.22, 0xffffff, 0.45, true),
        (Some("amber"), true) => (0xf7e6cb, 0xf3ede3, 0xf59e0b, 0.24, 0xffffff, 0.45, true),
        (Some("rose"), true) => (0xf8d8e2, 0xf3e8ec, 0xf43f5e, 0.22, 0xffffff, 0.45, true),
        (Some("sky"), true) => (0xd1e9fa, 0xe7eff6, 0x0ea5e9, 0.24, 0xffffff, 0.45, true),
        (Some("red"), true) => (0xf8dada, 0xf3e8e8, 0xf87171, 0.22, 0xffffff, 0.45, true),
        (Some("slate"), true) => (0xdfe2ec, 0xeceef3, 0x64748b, 0.20, 0xffffff, 0.45, true),
        (None, false) => (0x14151b, 0x0d0e12, 0x8b7cf6, 0.10, 0x38bdf8, 0.05, false),
        (None, true) => (0xe5e4ec, 0xeeedf2, 0x7c5cff, 0.08, 0xffffff, 0.40, false),
        (_, false) => (0x14151b, 0x0d0e12, 0x8b7cf6, 0.10, 0x38bdf8, 0.05, false),
        (_, true) => (0xe5e4ec, 0xeeedf2, 0x7c5cff, 0.08, 0xffffff, 0.40, false),
    };

    let shell_bg_1 = blend_rgb(bg1, glow1_hex, glow1_a * 0.45);
    let shell_bg_2 = blend_rgb(bg2, glow2_hex, glow2_a * 0.35);
    let shell_bg = shell_bg_1;
    let (tile_bg, tile_hover, row_hover, row_active, divider, shell_border) = if light {
        (
            gpui_kit::rgba(0xffffff8c),
            gpui_kit::rgba(0xffffffd4),
            gpui_kit::rgba(0x18182210),
            gpui_kit::rgba(0xffffffc8),
            gpui_kit::rgba(0x18182218),
            gpui_kit::rgba(0x1818221a),
        )
    } else {
        (
            gpui_kit::rgba(0xffffff11),
            gpui_kit::rgba(0xffffff1d),
            gpui_kit::rgba(0xffffff11),
            gpui_kit::rgba(0xffffff1c),
            gpui_kit::rgba(0xffffff17),
            gpui_kit::rgba(0xffffff16),
        )
    };

    SpacePalette {
        accent_hex,
        accent,
        accent_soft: theme::alpha(accent, if light { 0.14 } else { 0.17 }),
        accent_border: theme::alpha(accent, if light { 0.34 } else { 0.36 }),
        shell_bg,
        shell_bg_1,
        shell_bg_2,
        shell_border,
        tile_bg,
        tile_hover,
        row_hover,
        row_active,
        divider,
        is_tinted,
    }
}

/// Checks whether `session_id` lives anywhere inside `nodes` (including nested groups).
pub(crate) fn nodes_contain(nodes: &[Node], session_id: &str) -> bool {
    nodes.iter().any(|n| match n {
        Node::Session { session, .. } => session.id == session_id,
        Node::Group { children, .. } => nodes_contain(children, session_id),
    })
}

/// Visits every session inside `nodes` recursively.
pub(crate) fn visit_sessions<'a>(nodes: &'a [Node], f: &mut impl FnMut(&'a SessionInfo)) {
    for n in nodes {
        match n {
            Node::Session { session, .. } => f(session),
            Node::Group { children, .. } => visit_sessions(children, f),
        }
    }
}

/// Splits a Space's top-level nodes into Arc's **Pinned** (folders + pinned sessions)
/// and **Today** (ephemeral unpinned root sessions).
pub(crate) fn partition_pinned_and_today(nodes: &[Node]) -> (Vec<&Node>, Vec<&SessionInfo>) {
    let mut pinned = Vec::new();
    let mut today = Vec::new();
    for n in nodes {
        match n {
            Node::Group { .. } => pinned.push(n),
            Node::Session { pinned: true, .. } => pinned.push(n),
            Node::Session { session, pinned: false, .. } => today.push(session),
        }
    }
    (pinned, today)
}

/// Short initial for a Space icon pill (first uppercase letter/symbol).
pub(crate) fn space_initial(name: &str) -> String {
    name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into())
}

/// Groups `source_id` into `target_id`'s Dia-style split group (creating a new
/// 2-chat group at `target_id` or expanding a 2-chat group to 3). Returns `true`
/// if `groups` changed. Refuses to exceed `MAX_SPLIT_CHATS` (3).
pub(crate) fn group_into_split(groups: &mut Vec<Vec<String>>, source_id: &str, target_id: &str) -> bool {
    if source_id.is_empty() || target_id.is_empty() || source_id == target_id {
        return false;
    }
    let target_idx = groups.iter().position(|g| g.iter().any(|id| id == target_id));
    if let Some(ti) = target_idx {
        if groups[ti].iter().any(|id| id == source_id) {
            return false;
        }
        if groups[ti].len() >= MAX_SPLIT_CHATS {
            return false;
        }
    }
    // Remove `source_id` from any previous group first.
    for g in groups.iter_mut() {
        g.retain(|id| id != source_id);
    }
    groups.retain(|g| g.len() >= 2);
    // Re-locate `target_id` after possible compaction.
    if let Some(g) = groups.iter_mut().find(|g| g.iter().any(|id| id == target_id)) {
        if g.len() >= MAX_SPLIT_CHATS {
            return false;
        }
        g.push(source_id.to_owned());
    } else {
        groups.push(vec![target_id.to_owned(), source_id.to_owned()]);
    }
    true
}

/// Removes `id` from its split group, dissolving the group if fewer than 2 remain.
pub(crate) fn ungroup_from_split(groups: &mut Vec<Vec<String>>, id: &str) -> bool {
    let before = groups.clone();
    for g in groups.iter_mut() {
        g.retain(|x| x != id);
    }
    groups.retain(|g| g.len() >= 2);
    *groups != before
}

/// Moves `id` to where `target` sits in their shared split group, shifting
/// the panes in between. False when they aren't in the same group or are the
/// same pane.
pub(crate) fn move_in_split(groups: &mut [Vec<String>], id: &str, target: &str) -> bool {
    if id == target {
        return false;
    }
    let Some(g) = groups.iter_mut().find(|g| g.iter().any(|x| x == id) && g.iter().any(|x| x == target)) else {
        return false;
    };
    let from = g.iter().position(|x| x == id).unwrap();
    let to = g.iter().position(|x| x == target).unwrap();
    let moved = g.remove(from);
    g.insert(to, moved);
    true
}

/// Swaps `id` with the pane to its right (the last pane with the one to its left).
pub(crate) fn swap_in_split(groups: &mut [Vec<String>], id: &str) -> bool {
    let Some(g) = groups.iter_mut().find(|g| g.iter().any(|x| x == id)) else { return false };
    let i = g.iter().position(|x| x == id).unwrap();
    let j = if i + 1 < g.len() { i + 1 } else if i > 0 { i - 1 } else { return false };
    g.swap(i, j);
    true
}

/// Drops archived/deleted sessions from split groups, dissolving any under 2.
pub(crate) fn prune_split_groups(groups: &mut Vec<Vec<String>>, open_ids: &HashSet<&str>) -> bool {
    let before = groups.clone();
    for g in groups.iter_mut() {
        g.retain(|id| open_ids.contains(id.as_str()));
    }
    groups.retain(|g| g.len() >= 2);
    *groups != before
}

impl CodibyApp {
    /// Restores the last active Space and Dia split groups from `native-layout.json`.
    pub(crate) fn load_spaces_state(&mut self) {
        let saved = self.layout.stored(K_ACTIVE_SPACE);
        self.spaces.active = saved.filter(|s| !s.is_empty() && s != SPACE_ALL_KEY);
        if let Some(raw) = self.layout.stored(K_SPLIT_GROUPS) {
            if let Ok(parsed) = serde_json::from_str::<Vec<Vec<String>>>(&raw) {
                self.spaces.split_groups = parsed
                    .into_iter()
                    .map(|mut g| {
                        g.truncate(MAX_SPLIT_CHATS);
                        g
                    })
                    .filter(|g| g.len() >= 2)
                    .collect();
            }
        }
    }

    pub(crate) fn save_split_groups(&mut self) {
        if let Ok(raw) = serde_json::to_string(&self.spaces.split_groups) {
            self.layout.store(K_SPLIT_GROUPS, &raw);
        }
    }

    /// The split group (2–3 session IDs) containing `id`, if any.
    pub(crate) fn split_group_of(&self, id: &str) -> Option<&[String]> {
        self.spaces
            .split_groups
            .iter()
            .find(|g| g.iter().any(|x| x == id))
            .map(Vec::as_slice)
    }

    /// True if `id` is a non-anchor member of a split group (index >= 1), so the
    /// sidebar skips rendering it as a standalone row.
    pub(crate) fn is_split_secondary(&self, id: &str) -> bool {
        self.spaces
            .split_groups
            .iter()
            .any(|g| g.iter().skip(1).any(|x| x == id))
    }

    /// Active split group (2–3 open session IDs) if the active session is grouped.
    pub(crate) fn active_split_group(&self) -> Option<Vec<String>> {
        let active = self.active.as_deref()?;
        let group = self.split_group_of(active)?;
        let live: Vec<String> = group
            .iter()
            .filter(|id| self.sessions.iter().any(|s| s.id == **id && s.status != "archived"))
            .cloned()
            .collect();
        (live.len() >= 2).then_some(live)
    }

    /// Drops `source_id` onto `target_id` in the sidebar, grouping them at the
    /// destination slot and opening all grouped sessions side by side.
    pub(crate) fn group_session_into(&mut self, source_id: &str, target_id: &str, cx: &mut Context<Self>) {
        if !group_into_split(&mut self.spaces.split_groups, source_id, target_id) {
            return;
        }
        self.save_split_groups();
        if let Some(group) = self.split_group_of(target_id).map(|g| g.to_vec()) {
            for sid in &group {
                if !crate::new_session::is_pending(sid) {
                    self.client_for(sid).subscribe(sid);
                }
            }
        }
        self.select_session(source_id.to_owned(), cx);
    }

    /// Removes `id` from its split group back into a standalone sidebar session.
    /// Drops split pane `id` where `target` is (drag to reorder).
    pub(crate) fn reorder_split_pane(&mut self, id: &str, target: &str, cx: &mut Context<Self>) {
        if move_in_split(&mut self.spaces.split_groups, id, target) {
            self.save_split_groups();
            cx.notify();
        }
    }

    /// Swaps split pane `id` with its neighbour (the swap button).
    pub(crate) fn swap_split_pane(&mut self, id: &str, cx: &mut Context<Self>) {
        if swap_in_split(&mut self.spaces.split_groups, id) {
            self.save_split_groups();
            cx.notify();
        }
    }

    pub(crate) fn ungroup_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        let old_siblings: Vec<String> = self
            .split_group_of(id)
            .map(|g| g.iter().filter(|x| x.as_str() != id).cloned().collect())
            .unwrap_or_default();
        if !ungroup_from_split(&mut self.spaces.split_groups, id) {
            return;
        }
        self.save_split_groups();
        if !self.keep_subscriptions {
            let still_visible: HashSet<String> = self
                .active_split_group()
                .unwrap_or_else(|| self.active.clone().into_iter().collect())
                .into_iter()
                .collect();
            for sib in old_siblings {
                if !still_visible.contains(&sib) {
                    self.activity_left(&sib);
                }
            }
        }
        cx.notify();
    }

    /// Removes archived or deleted sessions from split groups.
    pub(crate) fn prune_splits(&mut self) {
        if self.sessions.is_empty() {
            return;
        }
        let open: HashSet<&str> = self
            .sessions
            .iter()
            .filter(|s| s.status != "archived")
            .map(|s| s.id.as_str())
            .collect();
        if prune_split_groups(&mut self.spaces.split_groups, &open) {
            self.save_split_groups();
        }
    }

    /// Spaces shown in the bottom rail and switcher: every project section,
    /// plus "No project" when it has sessions. The Hub (temporary chats) sits
    /// apart: see `hub_section`.
    pub(crate) fn space_sections(&self) -> Vec<&Section> {
        self.sections.iter().filter(|s| s.key != HUB_KEY).collect()
    }

    /// The Space of the temporary chats, while there are any.
    pub(crate) fn hub_section(&self) -> Option<&Section> {
        self.sections.iter().find(|s| s.key == HUB_KEY)
    }

    /// The currently active Space section, or `None` in the Inbox
    /// (or if the saved Space key no longer exists).
    pub(crate) fn active_space_section(&self) -> Option<&Section> {
        let key = self.spaces.active.as_deref()?;
        self.sections.iter().find(|s| s.key == key)
    }

    /// The Project definition matching `space_key`, if it is a named project.
    pub(crate) fn project_for_space(&self, space_key: &str) -> Option<&Project> {
        self.prefs.as_ref()?.projects.iter().find(|p| p.id == space_key)
    }

    /// Effective swatch id for a Space: local override in `native-layout.json`
    /// wins, otherwise the project's color from `prefs.projects`, otherwise a
    /// deterministic swatch from the Space's index so every Space feels distinct.
    pub(crate) fn space_swatch(&self, sec: &Section) -> &'static str {
        if let Some(custom) = self.layout.stored(&format!("{K_SPACE_TINT_PREFIX}{}", sec.key)) {
            if let Some(norm) = normalize_swatch(Some(&custom)) {
                return norm;
            }
        }
        if let Some(norm) = normalize_swatch(sec.color.as_deref()) {
            return norm;
        }
        if sec.key == "__none__" || sec.key == HUB_KEY {
            return "slate";
        }
        // Stable accent fallback for projects that have no color set yet.
        let idx = self.space_sections().iter().position(|s| s.key == sec.key).unwrap_or(0);
        SWATCHES[idx % (SWATCHES.len() - 1)].0
    }

    /// Ambient palette for the active Space (or neutral in the Inbox).
    pub(crate) fn active_space_palette(&self) -> SpacePalette {
        match self.active_space_section() {
            Some(sec) => palette_for(Some(self.space_swatch(sec))),
            None => palette_for(None),
        }
    }

    /// Highest-priority live activity inside a Space, for cross-Space badges.
    pub(crate) fn space_activity(&self, sec: &Section) -> SpaceActivity {
        let mut best = SpaceActivity::None;
        visit_sessions(&sec.nodes, &mut |s| {
            let act = match self.dot_state(s) {
                Dot::Waiting | Dot::Error => SpaceActivity::Attention,
                Dot::Working | Dot::Starting => SpaceActivity::Working,
                Dot::Done | Dot::Idle | Dot::Off => SpaceActivity::None,
            };
            if act > best {
                best = act;
            }
        });
        best
    }

    /// Switches to `key` (`None` = the Inbox, `Some(id)` = focused Space).
    pub(crate) fn select_space(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        // Remember which session was open in the Space we're leaving.
        if let Some(cur_sid) = self.active.clone() {
            let prev_key = self.spaces.active.clone().unwrap_or_else(|| SPACE_ALL_KEY.into());
            self.spaces.last_session.insert(prev_key, cur_sid);
        }
        // Validate target exists (if Some).
        let target = key.filter(|k| self.sections.iter().any(|s| &s.key == k));
        self.spaces.active = target.clone();
        self.spaces.tint_popover = false;
        self.spaces.switcher_open = false;
        self.layout.store(K_ACTIVE_SPACE, target.as_deref().unwrap_or(SPACE_ALL_KEY));

        // If we are on the Sessions view and switching into a specific Space,
        // restore that Space's last active session (or open its first session)
        // when the current active session belongs to a different Space.
        if self.nav == NavView::Sessions {
            if let Some(sec_key) = target.as_deref() {
                let already_in_space = self
                    .active
                    .as_deref()
                    .and_then(|sid| self.sections.iter().find(|s| s.key == sec_key).map(|sec| nodes_contain(&sec.nodes, sid)))
                    .unwrap_or(false);
                if !already_in_space {
                    let remembered = self
                        .spaces
                        .last_session
                        .get(sec_key)
                        .filter(|sid| {
                            self.sections
                                .iter()
                                .find(|s| s.key == sec_key)
                                .is_some_and(|sec| nodes_contain(&sec.nodes, sid))
                        })
                        .cloned();
                    let next_sid = remembered.or_else(|| {
                        let sec = self.sections.iter().find(|s| s.key == sec_key)?;
                        let mut first = None;
                        visit_sessions(&sec.nodes, &mut |s| {
                            if first.is_none() {
                                first = Some(s.id.clone());
                            }
                        });
                        first
                    });
                    if let Some(sid) = next_sid {
                        self.select_session(sid, cx);
                    } else {
                        self.new_session_in_active_space(cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Selects Space by 1-based index (`⌃1`–`⌃9`), or the Inbox for `0` (`⌃\``).
    pub(crate) fn select_space_index(&mut self, one_based: usize, cx: &mut Context<Self>) {
        if one_based == 0 {
            self.select_space(None, cx);
            return;
        }
        let key = self.space_sections().get(one_based - 1).map(|s| s.key.clone());
        if key.is_some() {
            self.select_space(key, cx);
        }
    }

    /// Steps to the next (+1) or previous (-1) Space (including the Inbox at index 0).
    pub(crate) fn step_space(&mut self, dir: isize, cx: &mut Context<Self>) {
        let mut keys: Vec<Option<String>> = vec![None];
        keys.extend(self.space_sections().into_iter().map(|s| Some(s.key.clone())));
        if keys.len() < 2 {
            return;
        }
        let cur = keys.iter().position(|k| *k == self.spaces.active).unwrap_or(0) as isize;
        let next = (cur + dir).rem_euclid(keys.len() as isize) as usize;
        self.select_space(keys[next].clone(), cx);
    }

    /// Ensures the active Space contains `session_id` (used when opening a
    /// session from the Board, Command Palette, or `⌃Tab`).
    pub(crate) fn sync_space_for_session(&mut self, session_id: &str) {
        let Some(cur_key) = self.spaces.active.as_deref() else { return };
        if self.sections.iter().find(|s| s.key == cur_key).is_some_and(|sec| nodes_contain(&sec.nodes, session_id)) {
            return;
        }
        if let Some(owner) = self.sections.iter().find(|sec| nodes_contain(&sec.nodes, session_id)) {
            let key = owner.key.clone();
            self.spaces.active = Some(key.clone());
            self.layout.store(K_ACTIVE_SPACE, &key);
        } else {
            self.spaces.active = None;
            self.layout.store(K_ACTIVE_SPACE, SPACE_ALL_KEY);
        }
    }

    /// Opens the New Session stage pre-seeded with the active Space's first folder (and host).
    pub(crate) fn new_session_in_active_space(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.active.take() {
            self.activity_left(&prev);
        }
        self.nav = NavView::Sessions;
        if let Some(space_key) = self.spaces.active.clone() {
            if let Some(proj) = self.project_for_space(&space_key).cloned() {
                if let Some(first_folder) = proj.folders.first() {
                    self.draft.cwd = Some(first_folder.clone());
                    self.draft.worktree_origin = None;
                    if let Some(fh) = proj.folder_hosts.first() {
                        let remote = self
                            .prefs
                            .as_ref()
                            .and_then(|p| self.sidebar_prefs(p).hosts.remote_of(fh));
                        match fh {
                            FolderHost::Local => {
                                self.draft.host = None;
                                self.draft.host_picked = false;
                            }
                            _ => {
                                if let Some(r) = remote.filter(|r| !r.starts_with("host:")) {
                                    self.draft.host = Some(r);
                                    self.draft.host_picked = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    /// Sets the custom tint swatch for the currently active Space.
    pub(crate) fn set_active_space_tint(&mut self, swatch: &str, cx: &mut Context<Self>) {
        let Some(key) = self.spaces.active.clone() else { return };
        self.layout.store(&format!("{K_SPACE_TINT_PREFIX}{key}"), swatch);
        cx.notify();
    }

    /// Toggles pin state for a session (`pinnedSessionIds` in `POST /preferences/update`).
    pub(crate) fn toggle_pin_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(prefs) = self.prefs.as_mut() else { return };
        if let Some(pos) = prefs.pinned.iter().position(|id| id == session_id) {
            prefs.pinned.remove(pos);
        } else {
            prefs.pinned.push(session_id.to_owned());
        }
        let next_pinned = prefs.pinned.clone();
        self.rebuild_sections();
        let port = api::server_port();
        let body = json!({ "pinnedSessionIds": next_pinned });
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", "/preferences/update", &body) {
                    eprintln!("codiby: pin session: {e}");
                }
            })
            .detach();
        cx.notify();
    }

    /// Pins or unpins a session in the Inbox only (`inboxPinnedSessionIds`).
    pub(crate) fn toggle_inbox_pin(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(prefs) = self.prefs.as_mut() else { return };
        if let Some(pos) = prefs.inbox_pinned.iter().position(|id| id == session_id) {
            prefs.inbox_pinned.remove(pos);
        } else {
            prefs.inbox_pinned.push(session_id.to_owned());
        }
        let port = api::server_port();
        let body = json!({ "inboxPinnedSessionIds": prefs.inbox_pinned });
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", "/preferences/update", &body) {
                    eprintln!("codiby: pin in inbox: {e}");
                }
            })
            .detach();
        cx.notify();
    }

    pub(crate) fn is_inbox_pinned(&self, session_id: &str) -> bool {
        self.prefs.as_ref().is_some_and(|p| p.inbox_pinned.iter().any(|id| id == session_id))
    }

    /// Returns idle unpinned Today sessions in the active Space that "Clear" can archive.
    pub(crate) fn clearable_today_sessions(&self) -> Vec<(String, u16)> {
        let Some(sec) = self.active_space_section() else { return Vec::new() };
        let (_, today) = partition_pinned_and_today(&sec.nodes);
        today
            .into_iter()
            .filter(|s| matches!(self.dot_state(s), Dot::Idle | Dot::Off | Dot::Done))
            .map(|s| (s.id.clone(), self.port_for(&s.id)))
            .collect()
    }

    /// Arc's "Clear" action: archives idle unpinned Today sessions in the active Space
    /// and shows an Undo toast.
    pub(crate) fn clear_today_in_active_space(&mut self, cx: &mut Context<Self>) {
        let Some(space_name) = self.active_space_section().map(|s| s.name.clone()) else { return };
        let entries = self.clearable_today_sessions();
        if entries.is_empty() {
            return;
        }
        let ids: Vec<String> = entries.iter().map(|(id, _)| id.clone()).collect();
        // If the active session is among the cleared ones, drop back to the stage.
        if self.active.as_deref().is_some_and(|a| ids.iter().any(|id| id == a)) {
            if let Some(prev) = self.active.take() {
                self.activity_left(&prev);
            }
        }
        // Optimistically mark archived locally so the UI responds immediately.
        for s in &mut self.sessions {
            if ids.iter().any(|id| id == &s.id) {
                s.status = "archived".into();
            }
        }
        self.rebuild_sections();

        let to_archive = entries.clone();
        cx.background_executor()
            .spawn(async move {
                for (id, port) in to_archive {
                    if let Err(e) = api::send_json(port, "POST", &format!("/sessions/{id}/update"), &json!({"status": "archived"})) {
                        eprintln!("codiby: clear today ({id}): {e}");
                    }
                }
            })
            .detach();

        self.spaces.toast_gen += 1;
        let generation = self.spaces.toast_gen;
        self.spaces.clear_toast = Some(ClearToast { space_name, entries, generation });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.spaces.clear_toast.as_ref().is_some_and(|t| t.generation == generation) {
                    this.spaces.clear_toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Undoes the last "Clear" action, unarchiving those sessions back into Today.
    pub(crate) fn undo_clear_today(&mut self, cx: &mut Context<Self>) {
        let Some(toast) = self.spaces.clear_toast.take() else { return };
        let ids: Vec<String> = toast.entries.iter().map(|(id, _)| id.clone()).collect();
        for s in &mut self.sessions {
            if ids.iter().any(|id| id == &s.id) {
                s.status = "open".into();
            }
        }
        self.rebuild_sections();
        let to_restore = toast.entries;
        cx.background_executor()
            .spawn(async move {
                for (id, port) in to_restore {
                    if let Err(e) = api::send_json(port, "POST", &format!("/sessions/{id}/update"), &json!({"status": "open"})) {
                        eprintln!("codiby: undo clear ({id}): {e}");
                    }
                }
            })
            .detach();
        cx.notify();
    }

    /// Dismisses open Space popovers (tint picker, titlebar switcher, session context menu).
    pub(crate) fn close_space_popovers(&mut self) {
        self.spaces.tint_popover = false;
        self.spaces.switcher_open = false;
        self.spaces.session_menu = None;
    }

    /// Whether any Space overlay popover is open (used to hide native `cx-html` views).
    pub(crate) fn space_popover_open(&self) -> bool {
        self.spaces.tint_popover || self.spaces.switcher_open || self.spaces.session_menu.is_some()
    }

    /// Opens the right-click context menu for a sidebar session row.
    pub(crate) fn open_session_menu(&mut self, session_id: String, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.spaces.tint_popover = false;
        self.spaces.switcher_open = false;
        self.spaces.session_menu = Some(SessionMenu { session_id, pos });
        cx.notify();
    }

    /// Starts inline rename for `session_id` inside the sidebar row.
    pub(crate) fn start_rename_session(&mut self, session_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        let current_name = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("Session name");
            st.set_value(current_name, window, cx);
            st
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _window, cx| match ev {
            InputEvent::PressEnter { .. } => this.commit_rename_session(cx),
            InputEvent::Blur => {
                this.spaces.renaming = None;
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.spaces.renaming = Some(SessionRename { session_id, input, _sub: sub });
        cx.notify();
    }

    /// Commits the active inline session rename (`POST /sessions/:id/update`).
    pub(crate) fn commit_rename_session(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.spaces.renaming.take() else { return };
        let name = r.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        let id = r.session_id;
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
            s.name = name.clone();
        }
        self.rebuild_sections();
        let port = self.port_for(&id);
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", &format!("/sessions/{id}/update"), &json!({"name": name})) {
                    eprintln!("codiby: rename session: {e}");
                }
            })
            .detach();
        cx.notify();
    }

    /// Forks a session (`POST /sessions/:id/branch`) and opens the newly created fork.
    pub(crate) fn fork_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        let port = self.port_for(id);
        let sid = id.to_owned();
        cx.spawn(async move |this, cx| {
            let forked = cx
                .background_executor()
                .spawn(async move {
                    let res = api::send_json(port, "POST", &format!("/sessions/{sid}/branch"), &json!({}));
                    match res {
                        Ok(v) => v.get("id").and_then(Value::as_str).map(str::to_owned),
                        Err(e) => {
                            eprintln!("codiby: fork session: {e}");
                            None
                        }
                    }
                })
                .await;
            if let Some(new_id) = forked {
                let _ = this.update(cx, |this, cx| this.open_session(new_id, cx));
            }
        })
        .detach();
        cx.notify();
    }

    /// Archives a session from the sidebar (`POST /sessions/:id/update { status: "archived" }`).
    pub(crate) fn archive_session_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        if ungroup_from_split(&mut self.spaces.split_groups, id) {
            self.save_split_groups();
        }
        if self.active.as_deref() == Some(id) {
            if let Some(prev) = self.active.take() {
                self.activity_left(&prev);
            }
        }
        if crate::new_session::is_pending(id) {
            self.discard_pending_session(id);
            self.chats.remove(id);
            self.refresh_session_rows();
            cx.notify();
            return;
        }
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
            s.status = "archived".into();
        }
        self.rebuild_sections();
        let port = self.port_for(id);
        let sid = id.to_owned();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", &format!("/sessions/{sid}/update"), &json!({"status": "archived"})) {
                    eprintln!("codiby: archive session: {e}");
                }
            })
            .detach();
        cx.notify();
    }

    /// Permanently deletes a session (`POST /sessions/:id/delete`).
    pub(crate) fn delete_session_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        if ungroup_from_split(&mut self.spaces.split_groups, id) {
            self.save_split_groups();
        }
        if self.active.as_deref() == Some(id) {
            if let Some(prev) = self.active.take() {
                self.activity_left(&prev);
            }
        }
        self.sessions.retain(|s| s.id != id);
        self.chats.remove(id);
        if crate::new_session::is_pending(id) {
            self.discard_pending_session(id);
            self.refresh_session_rows();
            cx.notify();
            return;
        }
        self.launch.deleting.insert(id.to_owned());
        self.remove_session_row(id);
        self.rebuild_sections();
        let port = self.port_for(id);
        let sid = id.to_owned();
        let del_sid = sid.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::send_json(port, "POST", &format!("/sessions/{del_sid}/delete"), &json!({})) })
                .await;
            if let Err(e) = res {
                eprintln!("codiby: delete session: {e}");
            }
            let _ = this.update(cx, |this, _| {
                this.launch.deleting.remove(&sid);
            });
        })
        .detach();
        cx.notify();
    }

    /// Renders the floating overlays owned by Spaces: the Space Tint customizer,
    /// the Titlebar Space Switcher dropdown, the session right-click menu, and
    /// the Clear-Today Undo toast.
    pub(crate) fn render_space_overlays(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if self.spaces.tint_popover {
            if let Some(el) = self.render_tint_popover(cx) {
                out.push(el);
            }
        }
        if self.spaces.switcher_open {
            out.push(self.render_space_switcher_popover(cx));
        }
        if let Some(el) = self.render_session_menu(window, cx) {
            out.push(el);
        }
        if let Some(toast) = self.render_clear_toast(cx) {
            out.push(toast);
        }
        out
    }

    fn render_session_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.spaces.session_menu.as_ref()?;
        let in_split = self.split_group_of(&menu.session_id).is_some();
        let vp = window.viewport_size();
        let sid_rename = menu.session_id.clone();
        let sid_fork = menu.session_id.clone();
        let sid_restart = menu.session_id.clone();
        let sid_copy_id = menu.session_id.clone();
        let sid_ungroup = menu.session_id.clone();
        let sid_archive = menu.session_id.clone();
        let sid_delete = menu.session_id.clone();
        let sid_new_grp = menu.session_id.clone();
        let cur_group = self.prefs.as_ref().and_then(|p| p.map.get(&menu.session_id).cloned());
        let mut group_targets: Vec<(String, String)> = self
            .prefs
            .as_ref()
            .map(|p| {
                p.groups
                    .values()
                    .filter(|g| g.id != crate::tree::DISPOSABLES_GROUP_ID)
                    .map(|g| (g.id.clone(), g.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        group_targets.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        group_targets.truncate(6);
        let menu_w = 196.;
        let menu_h = 290. + (group_targets.len() as f32) * 24.;
        let x = f32::from(menu.pos.x).clamp(8., (f32::from(vp.width) - menu_w - 8.).max(8.));
        let y = f32::from(menu.pos.y).clamp(8., (f32::from(vp.height) - menu_h - 8.).max(8.));

        let item = |id: &'static str, glyph: IconName, label: &'static str, danger: bool| {
            let fg = if danger { theme::rose_300() } else { theme::zinc_200() };
            let ic = if danger { theme::rose_300() } else { theme::zinc_400() };
            div()
                .id(id)
                .h(px(27.))
                .px(px(8.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(fg)
                .hover(move |s| s.bg(if danger { theme::red_500_10() } else { theme::surface_lighter() }))
                .cursor_pointer()
                .child(icon(glyph, 13., ic))
                .child(label)
        };

        let mut panel = div()
            .id("session-context-menu")
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(menu_w))
            .p(px(5.))
            .rounded(px(10.))
            .bg(theme::rgb(0x1c1d22))
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.5),
                offset: point(px(0.), px(12.)),
                blur_radius: px(28.),
                spread_radius: px(-6.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            // Opened from the Inbox: its own pin, apart from the Space's.
            .when(self.spaces.active.is_none(), |d| {
                let sid = menu.session_id.clone();
                let label = if self.is_inbox_pinned(&sid) { "Unpin from Inbox" } else { "Pin in Inbox" };
                d.child(item("ctx-inbox-pin", IconName::Pin, label, false).on_click(cx.listener(move |this, _, _, cx| {
                    this.spaces.session_menu = None;
                    this.toggle_inbox_pin(&sid, cx);
                })))
            })
            .child(item("ctx-rename", IconName::Pencil, "Rename", false).on_click(cx.listener(move |this, _, window, cx| {
                this.start_rename_session(sid_rename.clone(), window, cx);
            })))
            .child(item("ctx-fork", IconName::GitFork, "Fork", false).on_click(cx.listener(move |this, _, _, cx| {
                this.fork_session(&sid_fork, cx);
            })))
            .child(item("ctx-restart", IconName::RefreshCw, "Restart Provider", false).on_click(cx.listener(move |this, _, _, cx| {
                this.spaces.session_menu = None;
                this.restart_session_by_id(sid_restart.clone(), cx);
            })))
            .child(item("ctx-copy-id", IconName::Copy, "Copy Session ID", false).on_click(cx.listener(move |this, _, _, cx| {
                this.spaces.session_menu = None;
                cx.write_to_clipboard(ClipboardItem::new_string(sid_copy_id.clone()));
                cx.notify();
            })))
            .when(in_split, |d| {
                d.child(item("ctx-ungroup", IconName::Unlink, "Ungroup Split", false).on_click(cx.listener(move |this, _, _, cx| {
                    this.ungroup_session(&sid_ungroup, cx);
                })))
            });

        // Move to Group section
        panel = panel
            .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()))
            .child(div().px(px(8.)).py(px(2.)).text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child("MOVE TO GROUP"))
            .child(item("ctx-new-grp", IconName::Plus, "New Group…", false).on_click(cx.listener(move |this, _, window, cx| {
                this.spaces.session_menu = None;
                this.create_tab_group(None, Some(sid_new_grp.clone()), window, cx);
            })));
        if cur_group.is_some() {
            let sid_rm = menu.session_id.clone();
            panel = panel.child(item("ctx-rm-grp", IconName::Unlink, "Remove from Group", false).on_click(cx.listener(move |this, _, _, cx| {
                this.move_session_to_group(&sid_rm, None, cx);
            })));
        }
        for (i, (gid, gname)) in group_targets.into_iter().enumerate() {
            let sid_mv = menu.session_id.clone();
            let is_cur = cur_group.as_deref() == Some(gid.as_str());
            panel = panel.child(
                div()
                    .id(("ctx-mv-grp", i))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .text_color(if is_cur { theme::zinc_100() } else { theme::zinc_300() })
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.move_session_to_group(&sid_mv, Some(&gid), cx);
                    }))
                    .child(icon(IconName::Folder, 12., theme::zinc_400()))
                    .child(div().flex_1().min_w_0().truncate().child(gname))
                    .when(is_cur, |d| d.child(icon(IconName::Check, 11., theme::zinc_300()))),
            );
        }

        let panel = panel
            .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()))
            .child(item("ctx-archive", IconName::Archive, "Close / Archive", false).on_click(cx.listener(move |this, _, _, cx| {
                this.close_session_with_undo(&sid_archive, cx);
            })))
            .child(item("ctx-delete", IconName::Trash, "Delete…", true).on_click(cx.listener(move |this, _, _, cx| {
                this.open_delete_session_modal(sid_delete.clone(), cx);
            })));

        Some(
            div()
                .id("session-menu-scrim")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.spaces.session_menu = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                    this.spaces.session_menu = None;
                    cx.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_tint_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sec = self.active_space_section()?;
        let active_swatch = self.space_swatch(sec);
        let mut swatches = div().flex().items_center().gap(px(8.));
        for &(id, _label, hex) in SWATCHES {
            let selected = id == active_swatch;
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("space-swatch-{id}")))
                    .size(px(22.))
                    .rounded_full()
                    .bg(gpui_kit::rgb(hex))
                    .border_2()
                    .border_color(if selected { gpui_kit::rgb(0xffffff) } else { gpui_kit::rgba(0x00000000) })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.set_active_space_tint(id, cx))),
            );
        }
        let panel = div()
            .id("space-tint-popover")
            .occlude()
            .absolute()
            .top(px(168.))
            .left(px(12.))
            .w(px(236.))
            .p(px(12.))
            .rounded(px(12.))
            .bg(theme::rgb(0x1c1d22))
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.45),
                offset: point(px(0.), px(14.)),
                blur_radius: px(32.),
                spread_radius: px(-8.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .gap(px(10.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(format!("{} tint", sec.name))),
            )
            .child(swatches)
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme::zinc_500())
                    .child("Tints the window shell, sidebar chrome, and active Space accents."),
            );
        Some(
            div()
                .id("space-tint-scrim")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.spaces.tint_popover = false;
                    cx.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_space_switcher_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = div().flex().flex_col().gap(px(2.));
        let all_active = self.spaces.active.is_none();
        let total_open: usize = self.space_sections().iter().map(|s| s.count).sum();
        rows = rows.child(
            div()
                .id("sw-space-all")
                .h(px(30.))
                .px(px(8.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(8.))
                .when(all_active, |d| d.bg(theme::surface_lighter()))
                .hover(|s| s.bg(theme::surface_light()))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.select_space(None, cx)))
                .child(
                    div()
                        .size(px(20.))
                        .rounded(px(5.))
                        .bg(theme::surface_lighter())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::Inbox, 12., theme::zinc_300())),
                )
                .child(div().flex_1().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_100()).child("Inbox"))
                .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(total_open.to_string()))
                .child(crate::ui::kbd(if cfg!(target_os = "macos") { "⌃`" } else { "Ctrl+`" })),
        );

        for (i, sec) in self.space_sections().into_iter().enumerate() {
            let active = self.spaces.active.as_deref() == Some(sec.key.as_str());
            let swatch = self.space_swatch(sec);
            let pal = palette_for(Some(swatch));
            let act = self.space_activity(sec);
            let key = sec.key.clone();
            let kbd_label = (i < 9).then(|| if cfg!(target_os = "macos") { format!("⌃{}", i + 1) } else { format!("Ctrl+{}", i + 1) });
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("sw-space-{}", sec.key)))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(active, |d| d.bg(pal.accent_soft))
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.select_space(Some(key.clone()), cx)))
                    .child(
                        div()
                            .relative()
                            .size(px(20.))
                            .rounded(px(5.))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent)
                            .child(space_initial(&sec.name)),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_100()).child(sec.name.clone()))
                    .when(act != SpaceActivity::None, |d| {
                        let c = if act == SpaceActivity::Attention { theme::dot_wait() } else { theme::dot_run() };
                        d.child(div().size(px(6.)).rounded_full().bg(c))
                    })
                    .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(sec.count.to_string()))
                    .when_some(kbd_label, |d, k| d.child(crate::ui::kbd(k))),
            );
        }

        let left_x = if self.layout.sidebar_collapsed { 44. } else { self.layout.sidebar_w + 14. };
        let panel = div()
            .id("space-switcher-popover")
            .occlude()
            .absolute()
            .top(px(50.))
            .left(px(left_x))
            .w(px(250.))
            .p(px(6.))
            .rounded(px(10.))
            .bg(theme::rgb(0x1c1d22))
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.45),
                offset: point(px(0.), px(14.)),
                blur_radius: px(32.),
                spread_radius: px(-8.),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(rows);

        div()
            .id("space-switcher-scrim")
            .absolute()
            .inset_0()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.spaces.switcher_open = false;
                cx.notify();
            }))
            .child(panel)
            .into_any_element()
    }

    fn render_clear_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.spaces.clear_toast.as_ref()?;
        let pal = self.active_space_palette();
        let n = toast.entries.len();
        let msg = format!(
            "Archived {} idle session{} in {}",
            n,
            if n == 1 { "" } else { "s" },
            toast.space_name
        );
        Some(
            div()
                .id("clear-today-toast")
                .occlude()
                .absolute()
                .bottom(px(32.))
                .left(px(16.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(theme::rgb(0x1c1d22))
                .border_1()
                .border_color(theme::border_light())
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.42),
                    offset: point(px(0.), px(10.)),
                    blur_radius: px(24.),
                    spread_radius: px(-6.),
                    inset: false,
                }])
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().text_size(px(12.)).text_color(theme::zinc_200()).child(msg))
                .child(
                    div()
                        .id("clear-today-undo")
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(pal.accent)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_kit::white())
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.undo_clear_today(cx)))
                        .child("Undo"),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn move_in_split_reorders_within_the_group() {
        let mut g = vec![ids(&["a", "b", "c"]), ids(&["x", "y"])];
        assert!(move_in_split(&mut g, "c", "a"));
        assert_eq!(g[0], ids(&["c", "a", "b"]));
        assert!(move_in_split(&mut g, "c", "b"));
        assert_eq!(g[0], ids(&["a", "b", "c"]));
        // Other group, same pane, unknown: untouched.
        assert!(!move_in_split(&mut g, "a", "x"));
        assert!(!move_in_split(&mut g, "a", "a"));
        assert!(!move_in_split(&mut g, "zz", "a"));
        assert_eq!(g, vec![ids(&["a", "b", "c"]), ids(&["x", "y"])]);
    }

    #[test]
    fn swap_in_split_takes_the_right_neighbour_or_the_left_one_at_the_end() {
        let mut g = vec![ids(&["a", "b", "c"])];
        assert!(swap_in_split(&mut g, "a"));
        assert_eq!(g[0], ids(&["b", "a", "c"]));
        assert!(swap_in_split(&mut g, "c"));
        assert_eq!(g[0], ids(&["b", "c", "a"]));
        assert!(!swap_in_split(&mut g, "nope"));
    }

    fn dummy_session(id: &str) -> SessionInfo {
        serde_json::from_value(json!({"id": id, "name": id, "cwd": "/tmp"})).unwrap()
    }

    #[test]
    fn normalizes_project_colors_to_space_swatches() {
        assert_eq!(normalize_swatch(Some("blue")), Some("sky"));
        assert_eq!(normalize_swatch(Some("green")), Some("emerald"));
        assert_eq!(normalize_swatch(Some("pink")), Some("rose"));
        assert_eq!(normalize_swatch(Some("violet")), Some("violet"));
        assert_eq!(normalize_swatch(None), None);
    }

    #[test]
    fn partitions_folders_and_pinned_from_today() {
        let g = crate::tree::Group {
            id: "g1".into(),
            name: "rust-ui".into(),
            color: None,
            icon: None,
            cwd: None,
            parent_id: None,
            project_id: None,
            allow_empty: false,
            index: 0,
            raw: serde_json::Value::Null,
        };
        let nodes = vec![
            Node::Group { group: g, depth: 0, children: vec![Node::Session { session: dummy_session("nested"), depth: 1, pinned: false }], count: 1 },
            Node::Session { session: dummy_session("pin1"), depth: 0, pinned: true },
            Node::Session { session: dummy_session("today1"), depth: 0, pinned: false },
            Node::Session { session: dummy_session("today2"), depth: 0, pinned: false },
        ];
        let (pinned, today) = partition_pinned_and_today(&nodes);
        assert_eq!(pinned.len(), 2);
        assert_eq!(today.len(), 2);
        assert!(nodes_contain(&nodes, "nested"));
        assert!(nodes_contain(&nodes, "today2"));
        assert!(!nodes_contain(&nodes, "missing"));
    }

    #[test]
    fn space_activity_orders_attention_above_working() {
        assert!(SpaceActivity::Attention > SpaceActivity::Working);
        assert!(SpaceActivity::Working > SpaceActivity::None);
    }

    #[test]
    fn split_groups_merge_up_to_three_and_ungroup() {
        let mut groups = Vec::new();
        assert!(!group_into_split(&mut groups, "a", "a"));
        assert!(group_into_split(&mut groups, "b", "a"));
        assert_eq!(groups, vec![vec!["a", "b"]]);
        // Duplicate in same group is ignored.
        assert!(!group_into_split(&mut groups, "a", "b"));
        // Third session joins the group.
        assert!(group_into_split(&mut groups, "c", "a"));
        assert_eq!(groups, vec![vec!["a", "b", "c"]]);
        // Fourth session is refused (max 3).
        assert!(!group_into_split(&mut groups, "d", "a"));
        assert_eq!(groups, vec![vec!["a", "b", "c"]]);
        // Ungrouping one leaves a 2-session split.
        assert!(ungroup_from_split(&mut groups, "b"));
        assert_eq!(groups, vec![vec!["a", "c"]]);
        // Ungrouping another dissolves the group.
        assert!(ungroup_from_split(&mut groups, "c"));
        assert!(groups.is_empty());
    }

    #[test]
    fn dragging_session_out_of_one_group_into_another_moves_cleanly() {
        let mut groups = vec![vec!["a".into(), "b".into()]];
        assert!(group_into_split(&mut groups, "b", "c"));
        assert_eq!(groups, vec![vec!["c", "b"]]);
    }
}
