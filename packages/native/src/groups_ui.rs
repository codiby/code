//! Tab Groups CRUD, Drag-and-Drop, Group Folder Dialog, Auto-Group Preview,
//! Session Delete Confirmation Modal (with worktree & dirty-state checks), and
//! Close/Archive Undo toast (`TabBar.tsx`, `GroupFolderDialog.tsx`, `ChatApp.tsx`).

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api;
use crate::app::{CodibyApp, new_message_id, urlencode};
use crate::theme;
use crate::tree::{self, Group};
use crate::ui::icon;

/// Standard 6 group colors matching `packages/ui/src/lib/tab-groups.ts`.
pub(crate) const GROUP_COLORS: &[(&str, u32)] = &[
    ("blue", 0x60a5fa),
    ("green", 0x34d399),
    ("amber", 0xfbbf24),
    ("violet", 0xa78bfa),
    ("red", 0xf87171),
    ("pink", 0xf472b6),
];

/// Quick-pick Lucide icon keys for Tab Groups (shared with `packages/ui/src/lib/group-icons.ts`).
pub(crate) const GROUP_ICONS: &[&str] = &[
    "folder", "code", "bug", "sparkles", "wrench", "rocket",
    "database", "terminal", "zap", "book", "beaker", "lock",
    "monitor", "git-branch",
];

/// Maps every persisted Lucide icon key from `packages/ui/src/lib/group-icons.ts`
/// to its `gpui_kit::assets::IconName`.
pub(crate) fn group_icon_name(key: &str) -> Option<IconName> {
    Some(match key {
        "folder" => IconName::Folder,
        "folder-open" => IconName::FolderOpen,
        "code" => IconName::Code,
        "bug" => IconName::Bug,
        "sparkles" => IconName::Sparkles,
        "wrench" => IconName::Wrench,
        "rocket" => IconName::Rocket,
        "database" => IconName::Database,
        "terminal" => IconName::Terminal,
        "zap" => IconName::Zap,
        "book" => IconName::BookOpen,
        "beaker" => IconName::Beaker,
        "lock" => IconName::Lock,
        "server" => IconName::Server,
        "box" => IconName::Box,
        "package" => IconName::Package,
        "git-branch" => IconName::GitBranch,
        "git-commit" => IconName::GitCommitHorizontal,
        "git-merge" => IconName::GitMerge,
        "git-pr" => IconName::GitPullRequest,
        "file" => IconName::File,
        "file-text" => IconName::FileText,
        "file-code" => IconName::FileCode,
        "files" => IconName::Files,
        "alert" => IconName::CircleAlert,
        "warning" => IconName::TriangleAlert,
        "check" => IconName::CircleCheck,
        "info" => IconName::Info,
        "play" => IconName::Play,
        "pause" => IconName::Pause,
        "refresh" => IconName::RefreshCw,
        "settings" => IconName::Settings,
        "hammer" => IconName::Hammer,
        "tag" => IconName::Tag,
        "hash" => IconName::Hash,
        "star" => IconName::Star,
        "heart" => IconName::Heart,
        "bookmark" => IconName::Bookmark,
        "flag" => IconName::Flag,
        "pin" => IconName::Pin,
        "mail" => IconName::Mail,
        "message" => IconName::MessageCircle,
        "phone" => IconName::Phone,
        "send" => IconName::Send,
        "clock" => IconName::Clock,
        "calendar" => IconName::Calendar,
        "timer" => IconName::Timer,
        "cloud" => IconName::Cloud,
        "sun" => IconName::Sun,
        "moon" => IconName::Moon,
        "flame" => IconName::Flame,
        "smartphone" => IconName::Smartphone,
        "monitor" => IconName::Monitor,
        "cpu" => IconName::Cpu,
        "user" => IconName::User,
        "users" => IconName::Users,
        "key" => IconName::Key,
        "shield" => IconName::Shield,
        "layout" => IconName::LayoutDashboard,
        "layers" => IconName::Layers,
        "grid" => IconName::LayoutGrid,
        "chart" => IconName::ChartColumn,
        "activity" => IconName::Activity,
        "trending-up" => IconName::TrendingUp,
        "coffee" => IconName::Coffee,
        "brain" => IconName::Brain,
        "lightbulb" => IconName::Lightbulb,
        "camera" => IconName::Camera,
        "map" => IconName::Map,
        "globe" => IconName::Globe,
        "award" => IconName::Award,
        "trophy" => IconName::Trophy,
        "gift" => IconName::Gift,
        "atom" => IconName::Atom,
        "music" => IconName::Music,
        "image" => IconName::Image,
        "compass" => IconName::Compass,
        _ => return None,
    })
}

/// Renders a Tab Group's leading glyph: known Lucide keys render as SVG icons,
/// custom non-ASCII emoji strings render as a single non-wrapping glyph, and
/// anything else (empty or unknown ASCII slug) falls back to the folder icon.
pub(crate) fn render_group_glyph(icon_key: Option<&str>, expanded: bool, color: Rgba) -> AnyElement {
    match icon_key.map(str::trim).filter(|s| !s.is_empty()) {
        Some(k) if group_icon_name(k).is_some() => {
            icon(group_icon_name(k).unwrap(), 14., color).into_any_element()
        }
        Some(em) if !em.is_ascii() => div()
            .w(px(15.))
            .flex_none()
            .overflow_hidden()
            .whitespace_nowrap()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.5))
            .child(em.to_owned())
            .into_any_element(),
        _ => icon(if expanded { IconName::FolderOpen } else { IconName::Folder }, 14., color).into_any_element(),
    }
}

/// Drag payload for reordering / nesting a Tab Group in the sidebar.
#[derive(Clone, Debug)]
pub(crate) struct GroupDrag {
    pub id: String,
    pub name: String,
}

pub(crate) struct GroupDragGhost(pub String);

impl Render for GroupDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border_light())
            .shadow_md()
            .text_size(px(12.))
            .text_color(theme::zinc_200())
            .child(self.0.clone())
    }
}

pub(crate) struct GroupContextMenu {
    pub group_id: String,
    pub pos: Point<Pixels>,
}

pub(crate) struct GroupRename {
    pub group_id: String,
    pub input: Entity<InputState>,
    _sub: Subscription,
}

pub(crate) struct GroupFolderDialog {
    pub group_id: String,
    pub group_name: String,
    pub input: Entity<InputState>,
    pub missing_dir: bool,
    _sub: Subscription,
}

#[derive(Clone, Debug)]
pub(crate) struct AutoGroupProposal {
    pub name: String,
    pub exists: bool,
    pub session_count: usize,
}

pub(crate) struct AutoGroupModal {
    pub loading: bool,
    pub applying: bool,
    pub proposals: Vec<AutoGroupProposal>,
    pub total_moved: usize,
    pub error: Option<String>,
}

pub(crate) struct DeleteSessionModal {
    pub session_id: String,
    pub session_name: String,
    pub cwd: String,
    pub is_worktree: bool,
    pub remove_worktree: bool,
    pub checking_dirty: bool,
    pub dirty_count: usize,
}

pub(crate) struct WorktreeItem {
    pub session_id: String,
    pub session_name: String,
    pub cwd: String,
    pub remove: bool,
}

pub(crate) struct DeleteGroupModal {
    pub group_id: String,
    pub group_name: String,
    pub group_ids: Vec<String>,
    pub session_ids: Vec<String>,
    pub worktrees: Vec<WorktreeItem>,
}

pub(crate) struct UndoCloseToast {
    pub session_id: String,
    pub session_name: String,
    pub expires_at: Instant,
}

#[derive(Default)]
pub(crate) struct GroupsUiState {
    pub group_by_status: bool,
    pub group_menu: Option<GroupContextMenu>,
    pub renaming_group: Option<GroupRename>,
    pub folder_dialog: Option<GroupFolderDialog>,
    pub auto_group_modal: Option<AutoGroupModal>,
    pub delete_session_modal: Option<DeleteSessionModal>,
    pub delete_group_modal: Option<DeleteGroupModal>,
    pub undo_close_toast: Option<UndoCloseToast>,
}

/// True when `cwd` matches `.worktrees/<branch>` or legacy `.wt/<branch>`.
pub(crate) fn is_worktree_cwd(cwd: &str) -> bool {
    let norm = cwd.replace('\\', "/");
    norm.contains("/.worktrees/") || norm.contains("/.wt/")
}

/// True when a local group's configured folder no longer exists on disk.
pub(crate) fn is_missing_local_dir(cwd: Option<&str>, is_remote: bool) -> bool {
    if is_remote {
        return false;
    }
    let Some(p) = cwd.filter(|s| !s.is_empty()) else { return false };
    !Path::new(p).exists()
}

/// Maps a group's color name to its display `Rgba`.
pub(crate) fn group_color_rgba(color: Option<&str>) -> Option<Rgba> {
    color.and_then(tree::group_hex).map(theme::rgb)
}

impl CodibyApp {
    /// Persists the current `self.prefs` tab-group state (`tabGroups`,
    /// `tabGroupMap`, `groupOrder`) to the local bridge.
    fn persist_tab_groups(&self) {
        let Some(p) = &self.prefs else { return };
        let body = json!({
            "tabGroups": p.tab_groups_json(),
            "tabGroupMap": p.map,
            "groupOrder": p.group_order,
        });
        let port = api::server_port();
        std::thread::spawn(move || {
            let _ = api::send_json(port, "POST", "/preferences/update", &body);
        });
    }

    /// Creates a new Tab Group (optionally nested under `parent_id` or inside
    /// the active Space's project) and opens inline rename for it.
    pub(crate) fn create_tab_group(
        &mut self,
        parent_id: Option<String>,
        initial_session: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.prefs.as_mut() else { return };
        let id = format!("grp_{}", &new_message_id()[..8]);
        let color_idx = p.groups.len() % GROUP_COLORS.len();
        let color = GROUP_COLORS[color_idx].0.to_owned();
        let project_id = parent_id
            .as_deref()
            .and_then(|pid| p.groups.get(pid).and_then(|g| g.project_id.clone()))
            .or_else(|| self.spaces.active.clone().filter(|k| k != "__none__"));
        let index = p.groups.len();
        p.groups.insert(
            id.clone(),
            Group {
                id: id.clone(),
                name: "New Group".into(),
                color: Some(color),
                icon: None,
                cwd: None,
                parent_id: parent_id.clone(),
                project_id,
                allow_empty: true,
                index,
                raw: json!({}),
            },
        );
        if let Some(sid) = initial_session {
            p.map.insert(sid, id.clone());
        }
        if let Some(pid) = parent_id {
            self.expanded_groups.insert(pid);
        }
        self.expanded_groups.insert(id.clone());
        self.persist_tab_groups();
        self.rebuild_sections();
        self.start_rename_group(id, window, cx);
        cx.notify();
    }

    pub(crate) fn open_group_menu(&mut self, group_id: String, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        self.spaces.tint_popover = false;
        self.spaces.switcher_open = false;
        self.groups_ui.group_menu = Some(GroupContextMenu { group_id, pos });
        cx.notify();
    }

    pub(crate) fn start_rename_group(&mut self, group_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.groups_ui.group_menu = None;
        let current = self
            .prefs
            .as_ref()
            .and_then(|p| p.groups.get(&group_id))
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("Group name");
            s.set_value(current, window, cx);
            s
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::PressEnter { .. } => this.commit_rename_group(cx),
            InputEvent::Blur => this.commit_rename_group(cx),
            _ => {}
        });
        self.groups_ui.renaming_group = Some(GroupRename { group_id, input, _sub: sub });
        cx.notify();
    }

    pub(crate) fn commit_rename_group(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.groups_ui.renaming_group.take() else { return };
        let name = r.input.read(cx).value().trim().to_owned();
        if !name.is_empty() {
            if let Some(p) = self.prefs.as_mut() {
                if let Some(g) = p.groups.get_mut(&r.group_id) {
                    g.name = name;
                }
            }
            self.persist_tab_groups();
            self.rebuild_sections();
        }
        cx.notify();
    }

    pub(crate) fn cancel_rename_group(&mut self, cx: &mut Context<Self>) {
        if self.groups_ui.renaming_group.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_group_color(&mut self, group_id: &str, color: Option<String>, cx: &mut Context<Self>) {
        if let Some(p) = self.prefs.as_mut() {
            if let Some(g) = p.groups.get_mut(group_id) {
                g.color = color;
            }
        }
        self.persist_tab_groups();
        self.rebuild_sections();
        cx.notify();
    }

    pub(crate) fn set_group_icon(&mut self, group_id: &str, icon_str: Option<String>, cx: &mut Context<Self>) {
        if let Some(p) = self.prefs.as_mut() {
            if let Some(g) = p.groups.get_mut(group_id) {
                g.icon = icon_str;
            }
        }
        self.persist_tab_groups();
        self.rebuild_sections();
        cx.notify();
    }

    pub(crate) fn move_session_to_group(&mut self, session_id: &str, group_id: Option<&str>, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        if let Some(p) = self.prefs.as_mut() {
            match group_id {
                Some(gid) => {
                    p.map.insert(session_id.to_owned(), gid.to_owned());
                    self.expanded_groups.insert(gid.to_owned());
                }
                None => {
                    p.map.remove(session_id);
                }
            }
        }
        self.persist_tab_groups();
        self.rebuild_sections();
        cx.notify();
    }

    /// Nests `dragged_gid` inside `target_gid` (or un-nests to root if `target_gid` is `None`).
    pub(crate) fn nest_group(&mut self, dragged_gid: &str, target_gid: Option<&str>, cx: &mut Context<Self>) {
        let Some(p) = self.prefs.as_mut() else { return };
        if let Some(t) = target_gid {
            if t == dragged_gid || p.is_descendant(t, dragged_gid) {
                return;
            }
        }
        if let Some(g) = p.groups.get_mut(dragged_gid) {
            g.parent_id = target_gid.map(str::to_owned);
        }
        if let Some(t) = target_gid {
            self.expanded_groups.insert(t.to_owned());
        }
        self.persist_tab_groups();
        self.rebuild_sections();
        cx.notify();
    }

    /// Deep-expands or deep-collapses a group and all its descendant groups (Alt+click).
    pub(crate) fn toggle_group_deep(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let subtree = self.prefs.as_ref().map(|p| p.subtree_group_ids(group_id)).unwrap_or_else(|| vec![group_id.to_owned()]);
        let currently_open = self.expanded_groups.contains(group_id);
        for id in subtree {
            if currently_open {
                self.expanded_groups.remove(&id);
            } else {
                self.expanded_groups.insert(id);
            }
        }
        cx.notify();
    }

    pub(crate) fn ungroup_all_in_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.groups_ui.group_menu = None;
        if let Some(p) = self.prefs.as_mut() {
            let sub: HashSet<String> = p.subtree_group_ids(group_id).into_iter().collect();
            p.map.retain(|_, g| !sub.contains(g));
        }
        self.persist_tab_groups();
        self.rebuild_sections();
        cx.notify();
    }

    pub(crate) fn archive_group_subtree(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.groups_ui.group_menu = None;
        let sids: Vec<String> = match &self.prefs {
            Some(p) => {
                let sub: HashSet<String> = p.subtree_group_ids(group_id).into_iter().collect();
                p.map.iter().filter(|(_, g)| sub.contains(*g)).map(|(sid, _)| sid.clone()).collect()
            }
            None => Vec::new(),
        };
        for sid in sids {
            self.archive_session_by_id(&sid, cx);
        }
    }

    /// Opens a new instant session inside `group_id` (using the group's `cwd` if configured).
    pub(crate) fn new_session_in_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.groups_ui.group_menu = None;
        let cwd = self.prefs.as_ref().and_then(|p| p.groups.get(group_id)).and_then(|g| g.cwd.clone());
        if let Some(c) = cwd {
            self.draft.cwd = Some(c);
        }
        self.create_instant_session(cx);
        if let Some(active_id) = self.active.clone() {
            self.move_session_to_group(&active_id, Some(group_id), cx);
        }
    }

    // ── Group Folder Dialog (`GroupFolderDialog.tsx`) ────────────────────────

    pub(crate) fn open_group_folder_dialog(&mut self, group_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.groups_ui.group_menu = None;
        let (group_name, current_cwd) = self
            .prefs
            .as_ref()
            .and_then(|p| p.groups.get(&group_id))
            .map(|g| (g.name.clone(), g.cwd.clone().unwrap_or_default()))
            .unwrap_or_else(|| ("Group".into(), String::new()));
        let missing_dir = is_missing_local_dir(Some(current_cwd.as_str()).filter(|s| !s.is_empty()), false);
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("/path/to/folder");
            s.set_value(current_cwd, window, cx);
            s
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.save_group_folder_dialog(cx);
            }
        });
        self.groups_ui.folder_dialog = Some(GroupFolderDialog { group_id, group_name, input, missing_dir, _sub: sub });
        cx.notify();
    }

    pub(crate) fn save_group_folder_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dlg) = self.groups_ui.folder_dialog.take() else { return };
        let path = dlg.input.read(cx).value().trim().to_owned();
        if let Some(p) = self.prefs.as_mut() {
            if let Some(g) = p.groups.get_mut(&dlg.group_id) {
                g.cwd = if path.is_empty() { None } else { Some(path) };
            }
        }
        self.persist_tab_groups();
        self.rebuild_sections();
        cx.notify();
    }

    pub(crate) fn browse_group_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose group folder".into()),
        });
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(first) = paths.into_iter().next() {
                    let s = first.to_string_lossy().to_string();
                    let _ = cx.update_window(win, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            if let Some(dlg) = &mut this.groups_ui.folder_dialog {
                                dlg.missing_dir = false;
                                dlg.input.update(cx, |inp, cx| inp.set_value(s, window, cx));
                            }
                            cx.notify();
                        });
                    });
                }
            }
        })
        .detach();
    }

    // ── Auto-Group Preview Modal ─────────────────────────────────────────────

    pub(crate) fn open_auto_group_modal(&mut self, cx: &mut Context<Self>) {
        self.groups_ui.auto_group_modal = Some(AutoGroupModal {
            loading: true,
            applying: false,
            proposals: Vec::new(),
            total_moved: 0,
            error: None,
        });
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::get_json_within(port, "/sessions/auto-group", 8000) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(m) = &mut this.groups_ui.auto_group_modal {
                    m.loading = false;
                    match res {
                        Ok(v) => {
                            m.total_moved = v.get("moved").and_then(Value::as_u64).unwrap_or(0) as usize;
                            m.proposals = v
                                .get("groups")
                                .and_then(Value::as_array)
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|g| {
                                            Some(AutoGroupProposal {
                                                name: g.get("name")?.as_str()?.to_owned(),
                                                exists: g.get("exists").and_then(Value::as_bool).unwrap_or(false),
                                                session_count: g.get("sessionIds").and_then(Value::as_array).map_or(0, Vec::len),
                                            })
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                        }
                        Err(e) => m.error = Some(e.to_string()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn apply_auto_group(&mut self, cx: &mut Context<Self>) {
        let Some(m) = &mut self.groups_ui.auto_group_modal else { return };
        if m.applying {
            return;
        }
        m.applying = true;
        let port = api::server_port();
        let remote: Vec<Value> = self
            .sessions
            .iter()
            .filter(|s| s.remote_id.is_some() && s.status != "archived" && !s.cwd.is_empty())
            .map(|s| json!({ "id": s.id, "cwd": s.cwd }))
            .collect();
        cx.spawn(async move |this, cx| {
            let body = json!({ "dryRun": false, "remote": remote });
            let _ = cx
                .background_executor()
                .spawn(async move { api::send_json(port, "POST", "/sessions/auto-group", &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.groups_ui.auto_group_modal = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Close (Archive + Undo Toast) vs Delete Confirmation Modal ────────────

    /// Closes (archives) a session and shows a 6-second Undo toast.
    pub(crate) fn close_session_with_undo(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if crate::new_session::is_pending(session_id) {
            self.archive_session_by_id(session_id, cx);
            return;
        }
        let name = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Session".into());
        self.archive_session_by_id(session_id, cx);
        let sid = session_id.to_owned();
        let expires_at = Instant::now() + Duration::from_secs(6);
        self.groups_ui.undo_close_toast = Some(UndoCloseToast { session_id: sid.clone(), session_name: name, expires_at });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                if this.groups_ui.undo_close_toast.as_ref().is_some_and(|t| t.session_id == sid && Instant::now() >= t.expires_at) {
                    this.groups_ui.undo_close_toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn undo_close_session(&mut self, cx: &mut Context<Self>) {
        let Some(toast) = self.groups_ui.undo_close_toast.take() else { return };
        let port = self.port_for(&toast.session_id);
        let sid = toast.session_id.clone();
        self.patch_session_row(&sid, |s| s.status = "open".into());
        self.rebuild_sections();
        std::thread::spawn(move || {
            let _ = api::send_json(port, "POST", &format!("/sessions/{sid}/update"), &json!({ "status": "open" }));
        });
        self.select_session(toast.session_id, cx);
        cx.notify();
    }

    /// Opens the Delete Session Confirmation Modal, checking if the session's
    /// cwd is a worktree and whether it has uncommitted git changes.
    pub(crate) fn open_delete_session_modal(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.spaces.session_menu = None;
        let (session_name, cwd) = self
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| (s.name.clone(), s.cwd.clone()))
            .unwrap_or_else(|| ("Session".into(), String::new()));
        let is_wt = is_worktree_cwd(&cwd);
        self.groups_ui.delete_session_modal = Some(DeleteSessionModal {
            session_id: session_id.clone(),
            session_name,
            cwd: cwd.clone(),
            is_worktree: is_wt,
            remove_worktree: false,
            checking_dirty: is_wt,
            dirty_count: 0,
        });
        if is_wt {
            let port = self.port_for(&session_id);
            let sid_check = session_id.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move { api::get_json_within(port, &format!("/git-status?path={}", urlencode(&cwd)), 5000) })
                    .await;
                let dirty = res
                    .ok()
                    .and_then(|v| v.get("files").and_then(Value::as_array).map(Vec::len))
                    .unwrap_or(0);
                let _ = this.update(cx, |this, cx| {
                    if let Some(m) = &mut this.groups_ui.delete_session_modal {
                        if m.session_id == sid_check {
                            m.checking_dirty = false;
                            m.dirty_count = dirty;
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn confirm_delete_session(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.groups_ui.delete_session_modal.take() else { return };
        let sid = modal.session_id;
        let remove_wt = modal.is_worktree && modal.remove_worktree;
        let port = self.port_for(&sid);
        self.ungroup_session(&sid, cx);
        self.launch.deleting.insert(sid.clone());
        self.sessions.retain(|s| s.id != sid);
        self.chats.remove(&sid);
        if self.active.as_deref() == Some(sid.as_str()) {
            self.active = None;
        }
        self.rebuild_sections();
        let del_sid = sid.clone();
        cx.spawn(async move |this, cx| {
            let path = if remove_wt {
                format!("/sessions/{del_sid}/delete?purge=1&worktree=1")
            } else {
                format!("/sessions/{del_sid}/delete?purge=1")
            };
            let res = cx
                .background_executor()
                .spawn(async move { api::send_json(port, "POST", &path, &json!({})) })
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

    // ── Delete Group & Subtree Modal ─────────────────────────────────────────

    pub(crate) fn open_delete_group_modal(&mut self, group_id: String, cx: &mut Context<Self>) {
        self.groups_ui.group_menu = None;
        let Some(p) = &self.prefs else { return };
        let group_name = p.groups.get(&group_id).map(|g| g.name.clone()).unwrap_or_else(|| "Group".into());
        let group_ids = p.subtree_group_ids(&group_id);
        let group_set: HashSet<&str> = group_ids.iter().map(String::as_str).collect();
        let session_ids: Vec<String> = p
            .map
            .iter()
            .filter(|(_, g)| group_set.contains(g.as_str()))
            .map(|(sid, _)| sid.clone())
            .collect();
        let worktrees: Vec<WorktreeItem> = session_ids
            .iter()
            .filter_map(|sid| {
                let s = self.sessions.iter().find(|s| s.id == *sid)?;
                if is_worktree_cwd(&s.cwd) {
                    Some(WorktreeItem {
                        session_id: s.id.clone(),
                        session_name: s.name.clone(),
                        cwd: s.cwd.clone(),
                        remove: false,
                    })
                } else {
                    None
                }
            })
            .collect();
        self.groups_ui.delete_group_modal = Some(DeleteGroupModal { group_id, group_name, group_ids, session_ids, worktrees });
        cx.notify();
    }

    pub(crate) fn confirm_delete_group_subtree(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.groups_ui.delete_group_modal.take() else { return };
        let wt_remove: HashSet<String> = modal.worktrees.iter().filter(|w| w.remove).map(|w| w.session_id.clone()).collect();
        if let Some(p) = self.prefs.as_mut() {
            let gset: HashSet<&str> = modal.group_ids.iter().map(String::as_str).collect();
            p.groups.retain(|id, _| !gset.contains(id.as_str()));
            p.map.retain(|_, g| !gset.contains(g.as_str()));
        }
        self.persist_tab_groups();
        for sid in modal.session_ids {
            let port = self.port_for(&sid);
            let rm_wt = wt_remove.contains(&sid);
            self.ungroup_session(&sid, cx);
            self.launch.deleting.insert(sid.clone());
            self.sessions.retain(|s| s.id != sid);
            self.chats.remove(&sid);
            if self.active.as_deref() == Some(sid.as_str()) {
                self.active = None;
            }
            let del_sid = sid.clone();
            cx.spawn(async move |this, cx| {
                let path = if rm_wt {
                    format!("/sessions/{del_sid}/delete?purge=1&worktree=1")
                } else {
                    format!("/sessions/{del_sid}/delete?purge=1")
                };
                let _ = cx
                    .background_executor()
                    .spawn(async move { api::send_json(port, "POST", &path, &json!({})) })
                    .await;
                let _ = this.update(cx, |this, _| {
                    this.launch.deleting.remove(&sid);
                });
            })
            .detach();
        }
        self.rebuild_sections();
        cx.notify();
    }

    /// True if any modal/menu owned by `groups_ui` is open.
    pub(crate) fn groups_overlay_open(&self) -> bool {
        self.groups_ui.group_menu.is_some()
            || self.groups_ui.folder_dialog.is_some()
            || self.groups_ui.auto_group_modal.is_some()
            || self.groups_ui.delete_session_modal.is_some()
            || self.groups_ui.delete_group_modal.is_some()
    }

    pub(crate) fn close_groups_overlays(&mut self) {
        self.groups_ui.group_menu = None;
        self.groups_ui.folder_dialog = None;
        self.groups_ui.auto_group_modal = None;
        self.groups_ui.delete_session_modal = None;
        self.groups_ui.delete_group_modal = None;
    }

    // ── Rendering overlays & modals ──────────────────────────────────────────

    pub(crate) fn render_groups_overlays(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(el) = self.render_group_context_menu(window, cx) {
            out.push(el);
        }
        if let Some(el) = self.render_group_folder_dialog(cx) {
            out.push(el);
        }
        if let Some(el) = self.render_auto_group_modal(cx) {
            out.push(el);
        }
        if let Some(el) = self.render_delete_session_modal(cx) {
            out.push(el);
        }
        if let Some(el) = self.render_delete_group_modal(cx) {
            out.push(el);
        }
        if let Some(el) = self.render_undo_close_toast(cx) {
            out.push(el);
        }
        out
    }

    fn render_group_context_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.groups_ui.group_menu.as_ref()?;
        let group = self.prefs.as_ref().and_then(|p| p.groups.get(&menu.group_id))?;
        let gid = menu.group_id.clone();
        let vp = window.viewport_size();
        let menu_w = 228.;
        let menu_h = 340.;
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

        let cur_color = group.color.clone();
        let cur_icon = group.icon.clone();
        let has_cwd = group.cwd.is_some();

        let mut color_row = div().px(px(8.)).py(px(4.)).flex().items_center().gap(px(6.));
        for &(cname, hex) in GROUP_COLORS {
            let selected = cur_color.as_deref() == Some(cname);
            let gid_c = gid.clone();
            color_row = color_row.child(
                div()
                    .id(SharedString::from(format!("gcol-{cname}")))
                    .size(px(16.))
                    .rounded_full()
                    .bg(theme::rgb(hex))
                    .border_2()
                    .border_color(if selected { gpui_kit::white().into() } else { gpui_kit::transparent_black() })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_group_color(&gid_c, Some(cname.to_owned()), cx);
                    })),
            );
        }
        let gid_c0 = gid.clone();
        color_row = color_row.child(
            div()
                .id("gcol-clear")
                .px(px(5.))
                .h(px(18.))
                .rounded(px(4.))
                .text_size(px(10.))
                .text_color(theme::zinc_400())
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_group_color(&gid_c0, None, cx);
                }))
                .child("Auto"),
        );

        let mut icon_row = div().px(px(6.)).py(px(3.)).flex().flex_wrap().gap(px(3.));
        let icon_tint = group
            .color
            .as_deref()
            .and_then(crate::tree::group_hex)
            .map(rgb)
            .unwrap_or_else(theme::zinc_300);
        for (idx, &key) in GROUP_ICONS.iter().enumerate() {
            let selected = cur_icon.as_deref() == Some(key);
            let gid_i = gid.clone();
            let ico_el: AnyElement = match group_icon_name(key) {
                Some(name) => icon(name, 12.5, if selected { icon_tint } else { theme::zinc_400() }).into_any_element(),
                None => div().text_size(px(12.)).child(key).into_any_element(),
            };
            icon_row = icon_row.child(
                div()
                    .id(("gico", idx))
                    .size(px(22.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |d| d.bg(theme::surface_lighter()))
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_group_icon(&gid_i, Some(key.to_owned()), cx);
                    }))
                    .child(ico_el),
            );
        }
        if cur_icon.is_some() {
            let gid_i0 = gid.clone();
            icon_row = icon_row.child(
                div()
                    .id("gico-clear")
                    .h(px(22.))
                    .px(px(5.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .text_color(theme::zinc_400())
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_group_icon(&gid_i0, None, cx);
                    }))
                    .child("Clear"),
            );
        }

        let gid_new = gid.clone();
        let gid_sub = gid.clone();
        let gid_ren = gid.clone();
        let gid_dir = gid.clone();
        let gid_ung = gid.clone();
        let gid_arc = gid.clone();
        let gid_del = gid.clone();

        let panel = div()
            .id("group-context-menu")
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
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(item("gctx-new-sess", IconName::Plus, "New Session in Group", false).on_click(cx.listener(move |this, _, _, cx| {
                this.new_session_in_group(&gid_new, cx);
            })))
            .child(item("gctx-sub", IconName::Folder, "New Subgroup", false).on_click(cx.listener(move |this, _, window, cx| {
                this.groups_ui.group_menu = None;
                this.create_tab_group(Some(gid_sub.clone()), None, window, cx);
            })))
            .child(item("gctx-ren", IconName::Pencil, "Rename", false).on_click(cx.listener(move |this, _, window, cx| {
                this.start_rename_group(gid_ren.clone(), window, cx);
            })))
            .child(
                item("gctx-dir", IconName::FolderOpen, if has_cwd { "Change Folder…" } else { "Set Folder…" }, false).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.open_group_folder_dialog(gid_dir.clone(), window, cx);
                    },
                )),
            )
            .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()))
            .child(color_row)
            .child(icon_row)
            .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()))
            .child(item("gctx-ungroup", IconName::Unlink, "Ungroup All Sessions", false).on_click(cx.listener(move |this, _, _, cx| {
                this.ungroup_all_in_group(&gid_ung, cx);
            })))
            .child(item("gctx-archive", IconName::Archive, "Archive Group & Subtree", false).on_click(cx.listener(move |this, _, _, cx| {
                this.archive_group_subtree(&gid_arc, cx);
            })))
            .child(item("gctx-del", IconName::Trash, "Delete Group & Subtree…", true).on_click(cx.listener(move |this, _, _, cx| {
                this.open_delete_group_modal(gid_del.clone(), cx);
            })));

        Some(
            div()
                .id("group-menu-scrim")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.groups_ui.group_menu = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                    this.groups_ui.group_menu = None;
                    cx.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }

    fn render_group_folder_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dlg = self.groups_ui.folder_dialog.as_ref()?;
        let recent = self.recent_folders();
        Some(
            div()
                .id("group-folder-backdrop")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.groups_ui.folder_dialog = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("group-folder-card")
                        .w(px(460.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::border_light())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::zinc_100())
                                .child(format!("Folder for \"{}\"", dlg.group_name)),
                        )
                        .when(dlg.missing_dir, |d| {
                            d.child(
                                div()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .bg(theme::rgba(0xf59e0b1a))
                                    .border_1()
                                    .border_color(theme::rgba(0xf59e0b44))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(12.))
                                    .text_color(theme::amber_300())
                                    .child(icon(IconName::TriangleAlert, 14., theme::amber_400()))
                                    .child("The saved folder no longer exists on disk. Pick a new path or clear it."),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(theme::surface_light())
                                        .border_1()
                                        .border_color(theme::border_light())
                                        .child(Input::new(&dlg.input).appearance(false).text_size(px(12.5)).text_color(theme::zinc_100())),
                                )
                                .child(
                                    div()
                                        .id("gfd-browse")
                                        .h(px(32.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(theme::border_light())
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(theme::zinc_200())
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse_group_folder(window, cx);
                                        }))
                                        .child("Browse…"),
                                ),
                        )
                        .when(!recent.is_empty(), |d| {
                            d.child(
                                div()
                                    .id("gfd-recent-list")
                                    .max_h(px(140.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .children(recent.into_iter().take(6).enumerate().map(|(i, f)| {
                                        let pick = f.clone();
                                        div()
                                            .id(("gfd-recent", i))
                                            .h(px(24.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(11.))
                                            .text_color(theme::zinc_400())
                                            .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_200()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(d) = &mut this.groups_ui.folder_dialog {
                                                    d.missing_dir = false;
                                                    d.input.update(cx, |inp, cx| inp.set_value(pick.clone(), window, cx));
                                                }
                                                cx.notify();
                                            }))
                                            .child(f)
                                    })),
                            )
                        })
                        .child(
                            div()
                                .pt(px(4.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .id("gfd-clear")
                                        .h(px(30.))
                                        .px(px(10.))
                                        .rounded(px(8.))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(theme::rose_300())
                                        .hover(|s| s.bg(theme::red_500_10()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            if let Some(d) = &this.groups_ui.folder_dialog {
                                                d.input.update(cx, |inp, cx| inp.set_value("", window, cx));
                                            }
                                            this.save_group_folder_dialog(cx);
                                        }))
                                        .child("Clear Folder"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .id("gfd-cancel")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(theme::border_light())
                                                .flex()
                                                .items_center()
                                                .text_size(px(12.))
                                                .text_color(theme::zinc_300())
                                                .hover(|s| s.bg(theme::surface_lighter()))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.groups_ui.folder_dialog = None;
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        )
                                        .child(
                                            div()
                                                .id("gfd-save")
                                                .h(px(30.))
                                                .px(px(14.))
                                                .rounded(px(8.))
                                                .bg(theme::rgb(0x6d4ee0))
                                                .hover(|s| s.bg(theme::rgb(0x7c5cff)))
                                                .flex()
                                                .items_center()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(gpui_kit::white())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_group_folder_dialog(cx);
                                                }))
                                                .child("Save"),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_auto_group_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.groups_ui.auto_group_modal.as_ref()?;
        Some(
            div()
                .id("autogroup-backdrop")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.groups_ui.auto_group_modal = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("autogroup-card")
                        .w(px(420.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::border_light())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::zinc_100())
                                .child("Organize Tabs by Folder"),
                        )
                        .child(if m.loading {
                            div().text_size(px(12.5)).text_color(theme::zinc_400()).child("Scanning loose sessions…").into_any_element()
                        } else if let Some(err) = &m.error {
                            div().text_size(px(12.5)).text_color(theme::rose_300()).child(err.clone()).into_any_element()
                        } else if m.total_moved == 0 {
                            div().text_size(px(12.5)).text_color(theme::zinc_400()).child("All open sessions are already organized.").into_any_element()
                        } else {
                            div()
                                .id("ag-proposals-list")
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .children(m.proposals.iter().map(|p| {
                                    div()
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(theme::surface_light())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(icon(IconName::Folder, 13., theme::zinc_400()))
                                                .child(div().text_size(px(12.5)).text_color(theme::zinc_200()).child(p.name.clone()))
                                                .when(!p.exists, |d| {
                                                    d.child(
                                                        div()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(4.))
                                                            .bg(theme::rgba(0x7c5cff28))
                                                            .text_size(px(10.))
                                                            .text_color(theme::zinc_200())
                                                            .child("new"),
                                                    )
                                                }),
                                        )
                                        .child(div().text_size(px(11.5)).text_color(theme::zinc_400()).child(format!("{} sessions", p.session_count)))
                                }))
                                .into_any_element()
                        })
                        .child(
                            div()
                                .pt(px(4.))
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("ag-cancel")
                                        .h(px(30.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(theme::border_light())
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(theme::zinc_300())
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.groups_ui.auto_group_modal = None;
                                            cx.notify();
                                        }))
                                        .child("Close"),
                                )
                                .when(!m.loading && m.total_moved > 0, |d| {
                                    d.child(
                                        div()
                                            .id("ag-apply")
                                            .h(px(30.))
                                            .px(px(14.))
                                            .rounded(px(8.))
                                            .bg(theme::rgb(0x6d4ee0))
                                            .hover(|s| s.bg(theme::rgb(0x7c5cff)))
                                            .flex()
                                            .items_center()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(gpui_kit::white())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.apply_auto_group(cx);
                                            }))
                                            .child(if m.applying { "Organizing…".to_owned() } else { format!("Group {} sessions", m.total_moved) }),
                                    )
                                }),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_delete_session_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.groups_ui.delete_session_modal.as_ref()?;
        Some(
            div()
                .id("del-session-backdrop")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.groups_ui.delete_session_modal = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("del-session-card")
                        .w(px(430.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::border_light())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(icon(IconName::Trash, 15., theme::rose_300()))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::zinc_100())
                                        .child(format!("Delete \"{}\"?", m.session_name)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(theme::zinc_400())
                                .child("This permanently deletes the session and its conversation history. Use Close (×) or Archive to hide it reversibly instead."),
                        )
                        .when(m.is_worktree, |d| {
                            d.child(
                                div()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .bg(theme::surface_light())
                                    .border_1()
                                    .border_color(theme::border_light())
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .id("del-wt-toggle")
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(m) = &mut this.groups_ui.delete_session_modal {
                                                    m.remove_worktree = !m.remove_worktree;
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(15.))
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(if m.remove_worktree { theme::rose_300() } else { theme::zinc_500() })
                                                    .bg(if m.remove_worktree { theme::rgb(0xbe123c) } else { theme::surface() })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(m.remove_worktree, |c| c.child(icon(IconName::Check, 11., gpui_kit::white()))),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .text_color(theme::zinc_200())
                                                    .child(format!("Also delete git worktree ({})", crate::format::short_cwd(&m.cwd))),
                                            ),
                                    )
                                    .when(m.checking_dirty, |d| {
                                        d.child(div().text_size(px(11.)).text_color(theme::zinc_500()).child("Checking worktree for uncommitted changes…"))
                                    })
                                    .when(!m.checking_dirty && m.dirty_count > 0, |d| {
                                        d.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(11.5))
                                                .text_color(theme::amber_300())
                                                .child(icon(IconName::TriangleAlert, 13., theme::amber_400()))
                                                .child(format!("{} uncommitted change(s) will be lost if you delete the worktree.", m.dirty_count)),
                                        )
                                    }),
                            )
                        })
                        .child(
                            div()
                                .pt(px(4.))
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("del-cancel")
                                        .h(px(30.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(theme::border_light())
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(theme::zinc_300())
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.groups_ui.delete_session_modal = None;
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                                .child(
                                    div()
                                        .id("del-confirm")
                                        .h(px(30.))
                                        .px(px(14.))
                                        .rounded(px(8.))
                                        .bg(theme::rgb(0xbe123c))
                                        .hover(|s| s.bg(theme::rgb(0xe11d48)))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(gpui_kit::white())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_delete_session(cx);
                                        }))
                                        .child("Delete Permanently"),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_delete_group_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.groups_ui.delete_group_modal.as_ref()?;
        Some(
            div()
                .id("del-group-backdrop")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.groups_ui.delete_group_modal = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("del-group-card")
                        .w(px(440.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::border_light())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::zinc_100())
                                .child(format!("Delete group \"{}\" & subtree?", m.group_name)),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(theme::zinc_400())
                                .child(format!(
                                    "Removes {} group(s) and permanently deletes {} session(s).",
                                    m.group_ids.len(),
                                    m.session_ids.len()
                                )),
                        )
                        .when(!m.worktrees.is_empty(), |d| {
                            d.child(
                                div()
                                    .id("dg-worktrees-list")
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .p(px(10.))
                                    .rounded(px(8.))
                                    .bg(theme::surface_light())
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(div().text_size(px(11.)).text_color(theme::zinc_400()).child("Also remove worktrees:"))
                                    .children(m.worktrees.iter().enumerate().map(|(i, w)| {
                                        div()
                                            .id(("del-grp-wt", i))
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(dm) = &mut this.groups_ui.delete_group_modal {
                                                    if let Some(item) = dm.worktrees.get_mut(i) {
                                                        item.remove = !item.remove;
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(14.))
                                                    .rounded(px(3.))
                                                    .border_1()
                                                    .border_color(if w.remove { theme::rose_300() } else { theme::zinc_500() })
                                                    .bg(if w.remove { theme::rgb(0xbe123c) } else { theme::surface() })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(w.remove, |c| c.child(icon(IconName::Check, 10., gpui_kit::white()))),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(theme::zinc_200())
                                                    .child(format!("{} ({})", w.session_name, crate::format::short_cwd(&w.cwd))),
                                            )
                                    })),
                            )
                        })
                        .child(
                            div()
                                .pt(px(4.))
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("dg-cancel")
                                        .h(px(30.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(theme::border_light())
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(theme::zinc_300())
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.groups_ui.delete_group_modal = None;
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                                .child(
                                    div()
                                        .id("dg-confirm")
                                        .h(px(30.))
                                        .px(px(14.))
                                        .rounded(px(8.))
                                        .bg(theme::rgb(0xbe123c))
                                        .hover(|s| s.bg(theme::rgb(0xe11d48)))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(gpui_kit::white())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_delete_group_subtree(cx);
                                        }))
                                        .child("Delete Group"),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_undo_close_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.groups_ui.undo_close_toast.as_ref()?;
        Some(
            div()
                .id("undo-close-toast")
                .absolute()
                .bottom(px(20.))
                .left(px(20.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(theme::rgb(0x1c1d22))
                .border_1()
                .border_color(theme::border_light())
                .shadow_lg()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().text_size(px(12.)).text_color(theme::zinc_200()).child(format!("Closed \"{}\"", toast.session_name)))
                .child(
                    div()
                        .id("undo-close-btn")
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(theme::rgba(0x7c5cff30))
                        .hover(|s| s.bg(theme::rgba(0x7c5cff48)))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::zinc_100())
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.undo_close_session(cx);
                        }))
                        .child("Undo"),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Prefs;

    #[::core::prelude::v1::test]
    fn detects_worktree_paths() {
        assert!(is_worktree_cwd("/Users/a/repo/.worktrees/feat-x"));
        assert!(is_worktree_cwd("/Users/a/repo/.wt/bugfix"));
        assert!(!is_worktree_cwd("/Users/a/repo"));
    }

    #[::core::prelude::v1::test]
    fn subtree_and_cycle_detection_work() {
        let prefs = Prefs::parse(&json!({
            "tabGroups": {
                "g1": { "name": "Root", "color": "blue", "icon": "🚀", "cwd": "/tmp/a", "defaultModel": "opus" },
                "g2": { "name": "Child", "parentId": "g1" },
                "g3": { "name": "Grandchild", "parentId": "g2" }
            },
            "tabGroupMap": { "s1": "g2" }
        }));
        assert!(prefs.is_descendant("g3", "g1"));
        assert!(prefs.is_descendant("g1", "g1"));
        assert!(!prefs.is_descendant("g1", "g3"));
        let mut sub = prefs.subtree_group_ids("g1");
        sub.sort();
        assert_eq!(sub, vec!["g1", "g2", "g3"]);
        let serialized = prefs.tab_groups_json();
        assert_eq!(serialized["g1"]["icon"], "🚀");
        assert_eq!(serialized["g1"]["cwd"], "/tmp/a");
        assert_eq!(serialized["g1"]["defaultModel"], "opus");
    }

    #[::core::prelude::v1::test]
    fn maps_persisted_lucide_group_icon_keys() {
        assert_eq!(group_icon_name("monitor"), Some(IconName::Monitor));
        assert_eq!(group_icon_name("git-branch"), Some(IconName::GitBranch));
        assert_eq!(group_icon_name("timer"), Some(IconName::Timer));
        assert_eq!(group_icon_name("📇"), None);
        assert_eq!(group_icon_name("unknown-slug"), None);
        for key in GROUP_ICONS {
            assert!(group_icon_name(key).is_some(), "missing IconName mapping for {key}");
        }
    }
}
