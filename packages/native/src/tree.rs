//! Sidebar tree, ported from `lib/project-scope.ts` and `lib/group-tree.ts`:
//! one section per project (sorted by name), each holding the folders on the
//! way to its sessions, then a "No project" section for the rest.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::api::SessionInfo;

pub const DISPOSABLES_GROUP_ID: &str = "disposables";
/// The Space of the temporary chats (direct chats): last, and out of the way.
pub const HUB_KEY: &str = "__disposables__";
const ROOT: &str = "";

#[derive(Clone, Debug)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub cwd: Option<String>,
    pub parent_id: Option<String>,
    pub project_id: Option<String>,
    pub allow_empty: bool,
    /// Position in `tabGroups`; unlisted groups keep this order (`applyOrder`).
    pub index: usize,
    /// Original JSON object so unknown settings fields survive preference writes.
    pub raw: Value,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub folders: Vec<String>,
    /// Host of each folder, in step with `folders`.
    pub folder_hosts: Vec<FolderHost>,
}

/// Where a project folder lives, as stored: a host identity (`host_…`), a
/// legacy registry id, or neither (this machine).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderHost {
    Local,
    Host(String),
    Remote(String),
}

/// Translates folder hosts into this window's terms (`projectDefs` in
/// `ChatApp.tsx`): the local host identity and each remote's.
#[derive(Clone, Debug, Default)]
pub struct Hosts {
    pub local: Option<String>,
    /// remote id → `host_…`.
    pub remotes: HashMap<String, String>,
}

impl Hosts {
    /// The remote a folder belongs to: `None` = this machine, `Some("host:…")`
    /// for a host not reachable from here (matches no session).
    pub(crate) fn remote_of(&self, h: &FolderHost) -> Option<String> {
        match h {
            FolderHost::Local => None,
            FolderHost::Remote(r) => Some(r.clone()),
            FolderHost::Host(id) if self.local.as_deref() == Some(id.as_str()) => None,
            // Before `/host` answers, an unknown identity still reads as local
            // unless a remote claims it.
            FolderHost::Host(id) => match self.remotes.iter().find(|(_, h)| *h == id) {
                Some((r, _)) => Some(r.clone()),
                None if self.local.is_none() => None,
                None => Some(format!("host:{id}")),
            },
        }
    }
}

#[derive(Clone, Debug)]
pub enum Node {
    Group { group: Group, depth: usize, children: Vec<Node>, count: usize },
    Session { session: SessionInfo, depth: usize, pinned: bool },
}

#[derive(Clone, Debug)]
pub struct Section {
    pub key: String,
    pub name: String,
    pub color: Option<String>,
    pub nodes: Vec<Node>,
    pub count: usize,
}

/// `GROUP_HEX_COLOR` in `lib/tab-groups.ts`.
pub fn group_hex(color: &str) -> Option<u32> {
    Some(match color {
        "blue" => 0x60a5fa,
        "green" => 0x34d399,
        "amber" => 0xfbbf24,
        "violet" => 0xa78bfa,
        "red" => 0xf87171,
        "pink" => 0xf472b6,
        _ => return None,
    })
}

#[derive(Clone)]
pub struct Prefs {
    pub groups: HashMap<String, Group>,
    pub map: HashMap<String, String>,
    pub pinned: Vec<String>,
    /// Sessions pinned in the Inbox (`inboxPinnedSessionIds`), in pin order. Its
    /// own list: a Space's pins do not show in the Inbox, nor these in a Space.
    pub inbox_pinned: Vec<String>,
    pub group_order: HashMap<String, Vec<String>>,
    pub projects: Vec<Project>,
    pub hosts: Hosts,
}

fn str_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn trim_slash(p: &str) -> String {
    if p.len() > 1 { p.trim_end_matches(['/', '\\']).to_owned() } else { p.to_owned() }
}

impl Prefs {
    pub fn parse(p: &Value) -> Self {
        let mut groups = HashMap::new();
        if let Some(obj) = p.get("tabGroups").and_then(Value::as_object) {
            for (index, (id, g)) in obj.iter().enumerate() {
                groups.insert(
                    id.clone(),
                    Group {
                        id: id.clone(),
                        name: str_of(g, "name").unwrap_or_else(|| "Group".into()),
                        color: str_of(g, "color"),
                        icon: str_of(g, "icon"),
                        cwd: str_of(g, "cwd"),
                        parent_id: str_of(g, "parentId"),
                        project_id: str_of(g, "projectId"),
                        allow_empty: g.get("allowEmpty").and_then(Value::as_bool).unwrap_or(false),
                        index,
                        raw: g.clone(),
                    },
                );
            }
        }
        let map = p
            .get("tabGroupMap")
            .and_then(Value::as_object)
            .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
            .unwrap_or_default();
        let ids = |key: &str| -> Vec<String> {
            p.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default()
        };
        let pinned = ids("pinnedSessionIds");
        let inbox_pinned = ids("inboxPinnedSessionIds");
        let group_order = p
            .get("groupOrder")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        let ids = v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                        (k.clone(), ids)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut projects: Vec<Project> = p
            .get("projects")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(id, v)| {
                        let name = str_of(v, "name")?.trim().to_owned();
                        let raw: Vec<&Value> = v
                            .get("folders")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter(|f| str_of(f, "path").is_some_and(|p| !p.trim().is_empty())).collect())
                            .unwrap_or_default();
                        let folders = raw.iter().filter_map(|f| str_of(f, "path")).map(|p| trim_slash(p.trim())).collect();
                        let folder_hosts = raw
                            .iter()
                            .map(|f| match (str_of(f, "hostId"), str_of(f, "remoteId")) {
                                (Some(h), _) => FolderHost::Host(h),
                                (None, Some(r)) => FolderHost::Remote(r),
                                _ => FolderHost::Local,
                            })
                            .collect();
                        Some(Project { id: id.clone(), name, color: str_of(v, "color"), folders, folder_hosts })
                    })
                    .collect()
            })
            .unwrap_or_default();
        projects.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Prefs { groups, map, pinned, inbox_pinned, group_order, projects, hosts: Hosts::default() }
    }

    /// True when `candidate` is `ancestor` or a descendant of `ancestor`.
    pub fn is_descendant(&self, candidate: &str, ancestor: &str) -> bool {
        let mut cur = Some(candidate);
        let mut seen = HashSet::new();
        while let Some(id) = cur {
            if id == ancestor {
                return true;
            }
            if !seen.insert(id) {
                break;
            }
            cur = self.groups.get(id).and_then(|g| g.parent_id.as_deref());
        }
        false
    }

    /// All group IDs in the subtree rooted at `root` (including `root` itself).
    pub fn subtree_group_ids(&self, root: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_owned()];
        while let Some(id) = stack.pop() {
            if out.contains(&id) {
                continue;
            }
            out.push(id.clone());
            for g in self.groups.values() {
                if g.parent_id.as_deref() == Some(id.as_str()) {
                    stack.push(g.id.clone());
                }
            }
        }
        out
    }

    /// Serializes `self.groups` back into the `tabGroups` JSON object while
    /// preserving any unknown per-group settings fields (`defaultModel`, `env`, etc.).
    pub fn tab_groups_json(&self) -> Value {
        let mut out = serde_json::Map::new();
        for (id, g) in &self.groups {
            let mut obj = g.raw.as_object().cloned().unwrap_or_default();
            obj.insert("name".into(), Value::String(g.name.clone()));
            match &g.color {
                Some(c) if !c.is_empty() => {
                    obj.insert("color".into(), Value::String(c.clone()));
                }
                _ => {
                    obj.remove("color");
                }
            }
            match &g.icon {
                Some(ic) if !ic.is_empty() => {
                    obj.insert("icon".into(), Value::String(ic.clone()));
                }
                _ => {
                    obj.remove("icon");
                }
            }
            match &g.cwd {
                Some(c) if !c.is_empty() => {
                    obj.insert("cwd".into(), Value::String(c.clone()));
                }
                _ => {
                    obj.remove("cwd");
                }
            }
            match &g.parent_id {
                Some(p) if !p.is_empty() => {
                    obj.insert("parentId".into(), Value::String(p.clone()));
                }
                _ => {
                    obj.remove("parentId");
                }
            }
            match &g.project_id {
                Some(p) if !p.is_empty() => {
                    obj.insert("projectId".into(), Value::String(p.clone()));
                }
                _ => {
                    obj.remove("projectId");
                }
            }
            if g.allow_empty {
                obj.insert("allowEmpty".into(), Value::Bool(true));
            } else {
                obj.remove("allowEmpty");
            }
            out.insert(id.clone(), Value::Object(obj));
        }
        Value::Object(out)
    }

    fn ancestor_chain(&self, gid: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = Some(gid.to_owned());
        while let Some(id) = cur {
            if out.contains(&id) || !self.groups.contains_key(&id) {
                break;
            }
            cur = self.groups[&id].parent_id.clone();
            out.push(id);
        }
        out
    }
}

/// `sessionInProject`: in one of the project's folders, on that folder's host.
fn in_project(s: &SessionInfo, p: &Project, hosts: &Hosts) -> bool {
    let cwd = trim_slash(&s.cwd);
    !cwd.is_empty()
        && p.folders.iter().enumerate().any(|(i, f)| {
            let host = p.folder_hosts.get(i).map(|h| hosts.remote_of(h)).unwrap_or(None);
            host == s.remote_id
                && (cwd == *f || cwd.starts_with(&format!("{f}/")) || cwd.starts_with(&format!("{f}\\")))
        })
}

/// A direct chat: archived on its own unless it is kept or moved to a machine.
fn is_temporary(s: &SessionInfo, prefs: &Prefs) -> bool {
    s.disposable_ttl_ms.is_some() || prefs.map.get(&s.id).map(String::as_str) == Some(DISPOSABLES_GROUP_ID)
}

/// Builds the sections the sidebar shows with "All projects" selected.
pub fn sections(prefs: &Prefs, sessions: &[SessionInfo]) -> Vec<Section> {
    let open: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|s| s.status != "archived" && !is_temporary(s, prefs))
        .collect();
    let mut claimed = HashSet::new();
    let mut out = Vec::new();
    for p in &prefs.projects {
        let kept: Vec<&SessionInfo> = open.iter().copied().filter(|s| in_project(s, p, &prefs.hosts)).collect();
        let mut keep: HashSet<String> = HashSet::new();
        for s in &kept {
            claimed.insert(s.id.clone());
            if let Some(g) = prefs.map.get(&s.id) {
                keep.extend(prefs.ancestor_chain(g));
            }
        }
        for g in prefs.groups.values() {
            if g.project_id.as_deref() == Some(p.id.as_str()) {
                keep.extend(prefs.ancestor_chain(&g.id));
            }
        }
        keep_empty_children(prefs, &mut keep, |g| g.project_id.is_none() || g.project_id.as_deref() == Some(p.id.as_str()));
        let (nodes, count) = build_tree(prefs, &kept, &keep);
        out.push(Section { key: p.id.clone(), name: p.name.clone(), color: p.color.clone(), nodes, count });
    }
    let rest: Vec<&SessionInfo> = open.iter().copied().filter(|s| !claimed.contains(&s.id)).collect();
    let mut keep = HashSet::new();
    for s in &rest {
        if let Some(g) = prefs.map.get(&s.id) {
            keep.extend(prefs.ancestor_chain(g));
        }
    }
    let (nodes, count) = build_tree(prefs, &rest, &keep);
    if !nodes.is_empty() {
        out.push(Section { key: "__none__".into(), name: "No project".into(), color: None, nodes, count });
    }
    // Disposables (direct chats) sit apart from the tree, as the web's footer
    // list does; "Keep session" unfiles one and it moves back.
    let disposables: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|s| s.status != "archived" && is_temporary(s, prefs))
        .collect();
    let (nodes, count) = build_tree(prefs, &disposables, &HashSet::new());
    if !nodes.is_empty() {
        out.push(Section { key: HUB_KEY.into(), name: "Hub".into(), color: None, nodes, count });
    }
    out
}

fn keep_empty_children(prefs: &Prefs, keep: &mut HashSet<String>, ok: impl Fn(&Group) -> bool) {
    let used: HashSet<&String> = prefs.map.values().collect();
    loop {
        let add: Vec<String> = prefs
            .groups
            .values()
            .filter(|g| {
                !keep.contains(&g.id)
                    && g.allow_empty
                    && !used.contains(&g.id)
                    && g.parent_id.as_ref().is_some_and(|p| keep.contains(p))
                    && ok(g)
            })
            .map(|g| g.id.clone())
            .collect();
        if add.is_empty() {
            return;
        }
        keep.extend(add);
    }
}

fn build_tree(prefs: &Prefs, sessions: &[&SessionInfo], keep: &HashSet<String>) -> (Vec<Node>, usize) {
    let groups: HashMap<&str, &Group> =
        keep.iter().filter(|id| *id != DISPOSABLES_GROUP_ID).filter_map(|id| prefs.groups.get(id).map(|g| (id.as_str(), g))).collect();
    let parent_key = |g: &Group| -> String {
        match &g.parent_id {
            Some(p) if groups.contains_key(p.as_str()) => p.clone(),
            _ => ROOT.to_owned(),
        }
    };
    let mut by_parent: HashMap<String, Vec<&Group>> = HashMap::new();
    for g in groups.values() {
        by_parent.entry(parent_key(g)).or_default().push(g);
    }
    let mut by_group: HashMap<String, Vec<&SessionInfo>> = HashMap::new();
    for s in sessions {
        let key = prefs.map.get(&s.id).filter(|g| groups.contains_key(g.as_str())).cloned().unwrap_or_default();
        by_group.entry(key).or_default().push(s);
    }
    let pin_rank: HashMap<&str, usize> = prefs.pinned.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();

    fn level(
        key: &str,
        depth: usize,
        prefs: &Prefs,
        by_parent: &HashMap<String, Vec<&Group>>,
        by_group: &HashMap<String, Vec<&SessionInfo>>,
        pin_rank: &HashMap<&str, usize>,
        visiting: &mut HashSet<String>,
    ) -> (Vec<Node>, usize) {
        let mut nodes = Vec::new();
        let mut count = 0;
        let mut children: Vec<&Group> = by_parent.get(key).cloned().unwrap_or_default();
        let order = prefs.group_order.get(key);
        children.sort_by_key(|g| {
            let pos = order.and_then(|o| o.iter().position(|id| *id == g.id)).unwrap_or(usize::MAX);
            (pos, g.index)
        });
        for g in children {
            if !visiting.insert(g.id.clone()) {
                continue;
            }
            let (sub, n) = level(&g.id, depth + 1, prefs, by_parent, by_group, pin_rank, visiting);
            visiting.remove(&g.id);
            if n == 0 && sub.is_empty() && !g.allow_empty {
                continue;
            }
            count += n;
            nodes.push(Node::Group { group: g.clone(), depth, children: sub, count: n });
        }
        let mut own: Vec<&SessionInfo> = by_group.get(key).cloned().unwrap_or_default();
        own.sort_by(|a, b| {
            let (pa, pb) = (pin_rank.get(a.id.as_str()), pin_rank.get(b.id.as_str()));
            match (pa, pb) {
                (Some(x), Some(y)) => y.cmp(x),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => b.last_sent_at.total_cmp(&a.last_sent_at),
            }
        });
        count += own.len();
        for s in own {
            nodes.push(Node::Session { session: s.clone(), depth, pinned: pin_rank.contains_key(s.id.as_str()) });
        }
        (nodes, count)
    }

    level(ROOT, 0, prefs, &by_parent, &by_group, &pin_rank, &mut HashSet::new())
}

/// When a session last moved: its last sent message, or its last update or
/// creation for one that never sent anything.
fn last_activity(s: &SessionInfo) -> f64 {
    [s.last_sent_at, s.updated_at, s.created_at].into_iter().find(|t| *t > 0.0).unwrap_or(0.0)
}

/// Most recent activity first; ties fall back to the id so the order is stable
/// between renders.
pub fn sort_by_recent(sessions: &mut [&SessionInfo]) {
    sessions.sort_by(|a, b| last_activity(b).total_cmp(&last_activity(a)).then_with(|| a.id.cmp(&b.id)));
}

/// `formatTabAge` in `components/TabBar.tsx`.
pub fn format_age(ts_ms: f64, now_ms: f64) -> String {
    if ts_ms <= 0.0 {
        return String::new();
    }
    let sec = ((now_ms - ts_ms).max(0.0) / 1000.0) as i64;
    if sec < 45 {
        return "now".into();
    }
    let min = sec / 60;
    if min < 60 {
        return format!("{min}m");
    }
    let hr = min / 60;
    if hr < 24 {
        return format!("{hr}h");
    }
    let day = hr / 24;
    if day < 7 {
        return format!("{day}d");
    }
    let wk = day / 7;
    if wk < 5 {
        return format!("{wk}w");
    }
    format!("{}mo", day / 30)
}
