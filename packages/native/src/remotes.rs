//! Remote bridges, ported from the remote half of `lib/claude-client.ts`.
//!
//! The local bridge keeps the list of remotes (`GET /remotes`, re-sent as a
//! `remotes` frame on every edit) and owns the SSH tunnels to them
//! (`POST /remote-tunnels/:id/acquire` → a local port; `GET
//! /remote-tunnels/events` pushes the port again whenever the ssh master
//! respawns). Each remote then gets its own WebSocket straight to
//! `127.0.0.1:<port>/ws`, like `ensureRemoteConn`.
//!
//! Sessions a remote reports are stamped with its id, colour and name and
//! merged into `CodibyApp::sessions`; its tab groups fold into the sidebar by
//! name (`lib/remote-groups.ts`) and are never written back locally. Anything
//! addressed to a remote session goes through `client_for` / `port_for`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use serde::Deserialize;
use serde_json::Value;

use crate::api::{self, Client, Event, SessionInfo};
use crate::app::CodibyApp;
use crate::theme;
use crate::tree::{self, Group, Hosts, Node, Prefs};

/// Prefix of a remote group that has no local namesake (`remoteGroupKey`).
pub(crate) const REMOTE_GROUP_PREFIX: &str = "rmt:";

/// Fallback accent for a remote without a colour (`#a78bfa` in the web).
const REMOTE_ACCENT: u32 = 0xa78bfa;
const LOCAL_ACCENT: u32 = 0x71717a;

#[derive(Clone, Debug, Deserialize)]
struct RemoteTarget {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default, rename = "hostId")]
    host_id: Option<String>,
}

/// `{ remoteId, status, lastError, port }` from `/remote-tunnels/events`.
#[derive(Debug, Deserialize)]
struct TunnelEvent {
    #[serde(rename = "remoteId")]
    remote_id: String,
    status: String,
    #[serde(default, rename = "lastError")]
    last_error: Option<String>,
    #[serde(default)]
    port: Option<u16>,
}

pub(crate) struct Remote {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub host_id: Option<String>,
    /// Tunnel's local port; 0 until the bridge has handed one out.
    port: Arc<AtomicU16>,
    pub client: Client,
    /// `connecting | online | reconnecting | offline` (the web's `uiStatus`).
    pub tunnel: String,
    pub last_error: Option<String>,
    /// The direct WebSocket is open.
    pub ws_connected: bool,
    sessions: Vec<SessionInfo>,
    /// The remote's own groups, from its `preferences` frame.
    prefs: Option<Prefs>,
    /// `prefs.defaultModels` on that host: provider → model id.
    pub default_models: HashMap<String, String>,
    pub default_mode: Option<String>,
    acquiring: bool,
    _pump: Task<()>,
}

impl Remote {
    pub fn port(&self) -> u16 {
        self.port.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub(crate) struct Remotes {
    pub list: Vec<Remote>,
    /// The last `sessions` frame from the local bridge.
    local_sessions: Vec<SessionInfo>,
    /// sessionId → remoteId, kept across list refreshes so a session created
    /// a moment ago routes to its host before the remote broadcasts it.
    session_remote: HashMap<String, String>,
    /// `host_…` of the machine the local bridge runs on (`GET /host`).
    local_host: Option<String>,
    /// Acquires sent per remote; each holds a ref the bridge counts, handed
    /// back on quit.
    held: HashMap<String, usize>,
    started: bool,
    _tasks: Vec<Task<()>>,
    _quit: Option<Subscription>,
}

impl CodibyApp {
    // ── Routing ────────────────────────────────────────────────────────────

    /// The remote a session lives on, `None` for the local bridge.
    pub(crate) fn remote_of(&self, session_id: &str) -> Option<&Remote> {
        let rid = self.remotes.session_remote.get(session_id)?;
        self.remotes.list.iter().find(|r| &r.id == rid)
    }

    /// The socket that owns `session_id`: its remote's, else the local one.
    /// A session whose remote was removed falls back to the local client,
    /// which answers it as unknown.
    pub(crate) fn client_for(&self, session_id: &str) -> &Client {
        self.remote_of(session_id).map(|r| &r.client).unwrap_or(&self.client)
    }

    /// Port of the bridge that owns `session_id` for REST calls (`sessionBase`).
    /// A remote whose tunnel isn't up yet gives 0, which refuses the request
    /// instead of sending it to the local bridge (where it would 404 or, worse,
    /// act on a same-named local path).
    pub(crate) fn port_for(&self, session_id: &str) -> u16 {
        match self.remotes.session_remote.get(session_id) {
            Some(rid) => self.host_port(Some(rid)),
            None => api::server_port(),
        }
    }

    /// `port_for` for whichever session the workspace shows.
    pub(crate) fn active_port(&self) -> u16 {
        self.active.as_deref().map(|id| self.port_for(id)).unwrap_or_else(api::server_port)
    }

    /// Port of a host: `None` is the local bridge, an id is that remote's tunnel.
    pub(crate) fn host_port(&self, host: Option<&str>) -> u16 {
        match host {
            None => api::server_port(),
            Some(rid) => self.remotes.list.iter().find(|r| r.id == rid).map(Remote::port).unwrap_or(0),
        }
    }

    /// Host of the session the composer acts on, else the new-session draft's.
    pub(crate) fn composer_host(&self) -> Option<String> {
        match self.composer_target() {
            Some(id) => self.remotes.session_remote.get(&id).cloned(),
            None => self.draft.host.clone(),
        }
    }

    /// `defaultModelsByHost[host][provider]`.
    pub(crate) fn host_default_model(&self, provider: &str) -> Option<String> {
        match self.composer_host() {
            None => self.default_models.get(provider).cloned(),
            Some(rid) => self.remotes.list.iter().find(|r| r.id == rid)?.default_models.get(provider).cloned(),
        }
    }

    /// `defaultPermissionModeByHost[host]`.
    pub(crate) fn host_default_mode(&self) -> Option<String> {
        self.host_default_mode_for(self.composer_host().as_deref())
    }

    pub(crate) fn host_default_mode_for(&self, host: Option<&str>) -> Option<String> {
        match host {
            None => self.default_permission_mode.clone(),
            Some(rid) => self.remotes.list.iter().find(|r| r.id == rid)?.default_mode.clone(),
        }
    }

    /// Inserts a freshly created session into its owner list if the WS broadcast
    /// has not delivered it yet, avoiding any flicker when replacing a placeholder.
    pub(crate) fn upsert_session_row(&mut self, host: Option<&str>, sess: SessionInfo) {
        match host {
            None => {
                if !self.remotes.local_sessions.iter().any(|s| s.id == sess.id) {
                    self.remotes.local_sessions.push(sess);
                }
            }
            Some(rid) => {
                if let Some(r) = self.remotes.list.iter_mut().find(|r| r.id == rid) {
                    if !r.sessions.iter().any(|s| s.id == sess.id) {
                        r.sessions.push(sess);
                    }
                }
            }
        }
    }

    /// Removes a session from every owner list immediately (e.g. while DELETE is in flight).
    pub(crate) fn remove_session_row(&mut self, id: &str) {
        self.remotes.local_sessions.retain(|s| s.id != id);
        for r in &mut self.remotes.list {
            r.sessions.retain(|s| s.id != id);
        }
    }

    /// Updates a session across `self.sessions` and its owner list so a subsequent
    /// `merge_sessions` never reverts a local model/effort/mode/provider pick.
    pub(crate) fn patch_session_row(&mut self, id: &str, mut f: impl FnMut(&mut SessionInfo)) {
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) {
            f(s);
        }
        if let Some(s) = self.remotes.local_sessions.iter_mut().find(|s| s.id == id) {
            f(s);
        }
        for r in &mut self.remotes.list {
            if let Some(s) = r.sessions.iter_mut().find(|s| s.id == id) {
                f(s);
            }
        }
    }

    /// Records where a freshly created session lives (`createSession`).
    pub(crate) fn note_session_host(&mut self, session_id: &str, host: Option<&str>) {
        if let Some(rid) = host {
            self.remotes.session_remote.insert(session_id.to_owned(), rid.to_owned());
        }
    }

    // ── Discovery ──────────────────────────────────────────────────────────

    /// Runs on every local (re)connect: reload `/remotes` and, once, start
    /// following tunnel status and learn this machine's host identity.
    pub(crate) fn remotes_on_local_connected(&mut self, cx: &mut Context<Self>) {
        self.refresh_remotes(cx);
        if self.remotes.started {
            return;
        }
        self.remotes.started = true;
        let port = api::server_port();

        let host = cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, "/host") }).await;
            if let Some(id) = res.ok().and_then(|v| v.get("hostId").and_then(Value::as_str).map(str::to_owned)) {
                let _ = this.update(cx, |this, cx| {
                    this.remotes.local_host = Some(id);
                    this.rebuild_sections();
                    cx.notify();
                });
            }
        });

        let (tx, rx) = async_channel::unbounded::<TunnelEvent>();
        std::thread::Builder::new()
            .name("codiby-tunnels".into())
            .spawn(move || follow_tunnel_status(port, tx))
            .expect("spawn tunnel thread");
        let status = cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                if this.update(cx, |this, cx| this.on_tunnel_event(ev, cx)).is_err() {
                    break;
                }
            }
        });

        // A remote whose first acquire failed (host asleep, ssh refused) is
        // retried; the bridge respawns live masters on its own.
        let retry = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(30)).await;
            let alive = this.update(cx, |this, cx| {
                let ids: Vec<String> =
                    this.remotes.list.iter().filter(|r| r.port() == 0 && !r.acquiring).map(|r| r.id.clone()).collect();
                for id in ids {
                    this.acquire_tunnel(id, cx);
                }
            });
            if alive.is_err() {
                break;
            }
        });

        // Give every ref back so the bridge's grace timer can close idle masters.
        let quit = cx.on_app_quit(|this, _| {
            let held: Vec<(String, usize)> = this.remotes.held.drain().collect();
            let port = api::server_port();
            for (id, n) in held {
                for _ in 0..n {
                    let _ = api::send_json(port, "POST", &format!("/remote-tunnels/{}/release", enc(&id)), &Value::Null);
                }
            }
            async {}
        });
        self.remotes._tasks.extend([host, status, retry]);
        self.remotes._quit = Some(quit);
    }

    fn refresh_remotes(&mut self, cx: &mut Context<Self>) {
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, "/remotes") }).await;
            match res.and_then(|v| Ok(serde_json::from_value::<Vec<RemoteTarget>>(v)?)) {
                Ok(list) => {
                    let _ = this.update(cx, |this, cx| this.set_remotes(list, cx));
                }
                Err(e) => eprintln!("codiby: /remotes: {e}"),
            }
        })
        .detach();
    }

    /// `setRemotes`: open a connection per remote, drop the ones removed.
    fn set_remotes(&mut self, targets: Vec<RemoteTarget>, cx: &mut Context<Self>) {
        let keep: HashSet<&str> = targets.iter().map(|t| t.id.as_str()).collect();
        let before = self.remotes.list.len();
        self.remotes.list.retain(|r| keep.contains(r.id.as_str()));
        let removed = before != self.remotes.list.len();
        for t in targets {
            let name = t.name.clone().filter(|n| !n.is_empty()).or(t.host.clone()).unwrap_or_else(|| t.id.clone());
            if let Some(r) = self.remotes.list.iter_mut().find(|r| r.id == t.id) {
                r.name = name;
                r.color = t.color;
                r.host_id = t.host_id;
                continue;
            }
            let port = Arc::new(AtomicU16::new(0));
            let (client, events) = api::connect_to(port.clone(), &format!("codiby-ws-{}", t.id));
            let rid = t.id.clone();
            let pump = cx.spawn(async move |this, cx| {
                while let Ok(ev) = events.recv().await {
                    if this.update(cx, |this, cx| this.on_remote_event(&rid, ev, cx)).is_err() {
                        break;
                    }
                }
            });
            self.remotes.list.push(Remote {
                id: t.id.clone(),
                name,
                color: t.color,
                host_id: t.host_id,
                port,
                client,
                tunnel: "connecting".into(),
                last_error: None,
                ws_connected: false,
                sessions: Vec::new(),
                prefs: None,
                default_models: HashMap::new(),
                default_mode: None,
                acquiring: false,
                _pump: pump,
            });
            self.acquire_tunnel(t.id, cx);
        }
        if removed {
            let live: HashSet<String> = self.remotes.list.iter().map(|r| r.id.clone()).collect();
            self.remotes.session_remote.retain(|_, rid| live.contains(rid));
        }
        self.restamp_remote_sessions();
        self.merge_sessions();
        self.rebuild_sections();
        cx.notify();
    }

    fn acquire_tunnel(&mut self, rid: String, cx: &mut Context<Self>) {
        let Some(r) = self.remotes.list.iter_mut().find(|r| r.id == rid) else { return };
        r.acquiring = true;
        *self.remotes.held.entry(rid.clone()).or_default() += 1;
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let path = format!("/remote-tunnels/{}/acquire", enc(&rid));
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &Value::Null) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(r) = this.remotes.list.iter_mut().find(|r| r.id == rid) else { return };
                r.acquiring = false;
                match res.map(|v| v.get("port").and_then(Value::as_u64)) {
                    Ok(Some(p)) => {
                        r.port.store(p as u16, Ordering::Relaxed);
                        r.tunnel = "online".into();
                        r.last_error = None;
                    }
                    Ok(None) => r.tunnel = "offline".into(),
                    Err(e) => {
                        r.tunnel = "offline".into();
                        r.last_error = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_tunnel_event(&mut self, ev: TunnelEvent, cx: &mut Context<Self>) {
        let Some(r) = self.remotes.list.iter_mut().find(|r| r.id == ev.remote_id) else { return };
        if let Some(p) = ev.port.filter(|p| *p != 0) {
            r.port.store(p, Ordering::Relaxed);
        }
        r.tunnel = if ev.status == "idle" { "offline".into() } else { ev.status };
        r.last_error = ev.last_error;
        cx.notify();
    }

    /// The local bridge's `remotes` broadcast: the configured list changed.
    pub(crate) fn on_remotes_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) -> bool {
        if kind != "remotes" {
            return false;
        }
        if let Some(list) = frame.get("remotes").and_then(|v| serde_json::from_value::<Vec<RemoteTarget>>(v.clone()).ok()) {
            self.set_remotes(list, cx);
        }
        true
    }

    // ── Frames from a remote ───────────────────────────────────────────────

    fn on_remote_event(&mut self, rid: &str, ev: Event, cx: &mut Context<Self>) {
        let Some(idx) = self.remotes.list.iter().position(|r| r.id == rid) else { return };
        match ev {
            Event::Connected => {
                self.remotes.list[idx].ws_connected = true;
                let port = self.remotes.list[idx].port();
                self.load_provider_info_for(Some(rid.to_owned()), port, cx);
            }
            Event::Disconnected => self.remotes.list[idx].ws_connected = false,
            Event::Sessions(list) => {
                self.remotes.list[idx].sessions = list;
                self.restamp_remote_sessions();
                self.merge_sessions();
                self.rebuild_sections();
            }
            Event::Preferences(p) => {
                let r = &mut self.remotes.list[idx];
                r.default_models = p
                    .get("defaultModels")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
                    .unwrap_or_default();
                r.default_mode = p.get("defaultPermissionMode").and_then(Value::as_str).map(str::to_owned);
                r.prefs = Some(Prefs::parse(&p));
                self.rebuild_sections();
            }
            // A remote's own remotes, Slack, inbox and the like belong to that
            // machine's window, not this one; only session-scoped frames pass.
            Event::Raw { frame, .. } if frame.get("sessionId").and_then(Value::as_str).is_none() => {}
            other => return self.on_event(other, cx),
        }
        cx.notify();
    }

    /// Stamp each remote's rows with its id, colour and name, and refresh
    /// the session → remote routing table.
    fn restamp_remote_sessions(&mut self) {
        let local: HashSet<&str> = self.remotes.local_sessions.iter().map(|s| s.id.as_str()).collect();
        for r in &mut self.remotes.list {
            for s in &mut r.sessions {
                s.remote_id = Some(r.id.clone());
                s.remote_color = r.color.clone();
                s.remote_name = Some(r.name.clone());
                // `main-session` exists on every machine: an id the local
                // bridge owns stays local.
                if !local.contains(s.id.as_str()) {
                    self.remotes.session_remote.insert(s.id.clone(), r.id.clone());
                }
            }
        }
    }

    /// Hook for the local `sessions` frame.
    pub(crate) fn set_local_sessions(&mut self, list: Vec<SessionInfo>) {
        self.remotes.local_sessions = list;
        if !self.remotes.list.is_empty() {
            self.restamp_remote_sessions();
        }
        self.merge_sessions();
    }

    /// Snapshot of every real session id currently known across local + remote hosts.
    pub(crate) fn current_real_session_ids(&self) -> HashSet<String> {
        let mut ids: HashSet<String> = self.remotes.local_sessions.iter().map(|s| s.id.clone()).collect();
        for r in &self.remotes.list {
            ids.extend(r.sessions.iter().map(|s| s.id.clone()));
        }
        ids
    }

    /// Finds a newly arrived real session matching an in-flight placeholder (if the
    /// bridge already broadcast it over WS before `POST /sessions` returned).
    pub(crate) fn find_matching_real_session(&self, placeholder: &SessionInfo, baseline: &HashSet<String>) -> Option<String> {
        self.remotes
            .local_sessions
            .iter()
            .chain(self.remotes.list.iter().flat_map(|r| r.sessions.iter()))
            .find(|s| !self.launch.deleting.contains(&s.id) && !baseline.contains(&s.id) && pending_matches_real(placeholder, s))
            .map(|s| s.id.clone())
    }

    /// `mergeSessionsByOwner`: one row per id, the owner's.
    pub(crate) fn merge_sessions(&mut self) {
        let remotes: Vec<&[SessionInfo]> = self.remotes.list.iter().map(|r| r.sessions.as_slice()).collect();
        self.sessions = merge_session_rows(
            &self.remotes.local_sessions,
            &remotes,
            &self.launch.deleting,
            &self.launch.pending,
            &self.launch.pending_baseline,
        );
    }

    /// The prefs the sidebar renders: the local ones plus every remote's
    /// groups folded in by name, with folder hosts resolved.
    pub(crate) fn sidebar_prefs(&self, local: &Prefs) -> Prefs {
        let mut out = local.clone();
        out.hosts = Hosts {
            local: self.remotes.local_host.clone(),
            remotes: self.remotes.list.iter().filter_map(|r| Some((r.id.clone(), r.host_id.clone()?))).collect(),
        };
        let remotes: Vec<(&str, &Prefs)> =
            self.remotes.list.iter().filter_map(|r| Some((r.id.as_str(), r.prefs.as_ref()?))).collect();
        if remotes.is_empty() {
            return out;
        }
        let local_ids: HashSet<&str> = self.remotes.local_sessions.iter().map(|s| s.id.as_str()).collect();
        let (groups, map) = merge_remote_groups(&out.groups, &out.map, &remotes, &local_ids);
        out.groups = groups;
        out.map = map;
        out
    }

    // ── Views ──────────────────────────────────────────────────────────────

    /// Name pill on a session row (`TabRowVisual`'s remote badge).
    pub(crate) fn session_remote_badge(&self, s: &SessionInfo) -> Option<AnyElement> {
        let name = s.remote_name.as_deref()?;
        Some(remote_pill(name, s.remote_color.as_deref(), 8.5))
    }

    /// Pill on a folder whose sessions all sit on one remote, or that only
    /// exists on a remote (`groupRemoteInfo`).
    pub(crate) fn group_remote_badge(&self, group: &Group, children: &[Node]) -> Option<AnyElement> {
        let rid = match subtree_remote(children) {
            Some(Some(rid)) => rid,
            Some(None) => return None,
            None => remote_of_group_key(&group.id)?.to_owned(),
        };
        let r = self.remotes.list.iter().find(|r| r.id == rid)?;
        Some(remote_pill(&r.name, r.color.as_deref(), 9.))
    }

    /// Statusbar: the active remote session's tunnel, as the titlebar's
    /// port-forwards chip reports it (`TunnelDot` + `tunnelStatusLabel`).
    pub(crate) fn render_remote_status(&self) -> Option<AnyElement> {
        let r = self.active.as_deref().and_then(|id| self.remote_of(id))?;
        let status = if r.tunnel == "online" && !r.ws_connected { "reconnecting" } else { r.tunnel.as_str() };
        let (dot, label) = match status {
            "online" => (theme::emerald_400(), "tunnel up"),
            "connecting" => (theme::amber_400(), "connecting…"),
            "reconnecting" => (theme::amber_400(), "reconnecting…"),
            _ => (theme::zinc_500(), "tunnel offline"),
        };
        let accent = accent_of(r.color.as_deref());
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_color(theme::zinc_500())
                .child(div().size(px(6.)).rounded_full().bg(dot))
                .child(div().text_color(theme::rgb(accent)).child(r.name.clone()))
                .child(format!("· {label}"))
                .into_any_element(),
        )
    }

    /// The new-session stage's host chip: "Host" (dashed) until a host is
    /// picked, then the host's name in its colour (`GroupComposer`).
    pub(crate) fn render_host_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::menus::Menu;
        let (host_id, picked) = match self.composer_session() {
            Some(s) => (s.remote_id.as_deref(), true),
            None => (self.draft.host.as_deref(), self.draft.host_picked),
        };
        let host = host_id.and_then(|rid| self.remotes.list.iter().find(|r| r.id == rid));
        let (label, accent) = match (picked, host) {
            (false, _) => ("Host".to_owned(), LOCAL_ACCENT),
            (true, None) => ("Local".to_owned(), LOCAL_ACCENT),
            (true, Some(r)) => (r.name.clone(), accent_of(r.color.as_deref())),
        };
        let c = theme::rgb(accent);
        let open = self.open_menu == Some(Menu::Host);
        let chip = div()
            .id("new-host")
            .h(px(22.))
            .px(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme::alpha(c, 0.25))
            .bg(theme::alpha(c, if open { 0.16 } else { 0.08 }))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c)
            .hover(|s| s.bg(theme::alpha(c, 0.16)))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_menu(Menu::Host);
                cx.notify();
            }))
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .when(picked, |d| d.bg(c))
                    .when(!picked, |d| d.border_1().border_dashed().border_color(c)),
            )
            .child(label.to_uppercase())
            .child(crate::ui::icon(gpui_kit::assets::IconName::ChevronDown, 12., theme::alpha(c, 0.6)));
        div()
            .relative()
            .child(chip)
            .when(open, |d| d.child(self.render_menu(Menu::Host, Anchor::TopLeft, cx)))
            .into_any_element()
    }

    /// Menu rows for the host picker: `(label, sub, selected, host)`.
    pub(crate) fn host_menu_items(&self) -> Vec<(String, Option<String>, bool, Option<String>)> {
        let (current, picked) = match self.composer_session() {
            Some(s) => (s.remote_id.clone(), true),
            None => (self.draft.host.clone(), self.draft.host_picked),
        };
        let mut v = vec![("Local".to_owned(), None, picked && current.is_none(), None)];
        for r in &self.remotes.list {
            let sub = match r.tunnel.as_str() {
                "online" => None,
                "offline" => Some("Offline".to_owned()),
                _ => Some("Connecting…".to_owned()),
            };
            v.push((r.name.clone(), sub, current.as_deref() == Some(r.id.as_str()), Some(r.id.clone())));
        }
        v
    }

    /// Whether a folder is on `host` (for the folder menu's recents).
    pub(crate) fn folder_on_host(&self, host: &tree::FolderHost, want: Option<&str>) -> bool {
        let hosts = Hosts {
            local: self.remotes.local_host.clone(),
            remotes: self.remotes.list.iter().filter_map(|r| Some((r.id.clone(), r.host_id.clone()?))).collect(),
        };
        hosts.remote_of(host).as_deref() == want
    }

    /// The remote a project folder lives on (`None` = this machine).
    pub(crate) fn folder_remote(&self, host: &tree::FolderHost) -> Option<String> {
        let hosts = Hosts {
            local: self.remotes.local_host.clone(),
            remotes: self.remotes.list.iter().filter_map(|r| Some((r.id.clone(), r.host_id.clone()?))).collect(),
        };
        hosts.remote_of(host)
    }

    /// True when there is a remote to pick, so the stage shows the picker.
    pub(crate) fn has_remotes(&self) -> bool {
        !self.remotes.list.is_empty()
    }
}

/// `Some(Some(rid))`: every session below is on that remote; `Some(None)`:
/// mixed or local; `None`: no sessions at all.
fn subtree_remote(nodes: &[Node]) -> Option<Option<String>> {
    let mut found: Option<Option<String>> = None;
    fn walk(nodes: &[Node], found: &mut Option<Option<String>>) {
        for n in nodes {
            match n {
                Node::Session { session, .. } => match found {
                    None => *found = Some(session.remote_id.clone()),
                    Some(cur) if *cur != session.remote_id => *found = Some(None),
                    _ => {}
                },
                Node::Group { children, .. } => walk(children, found),
            }
        }
    }
    walk(nodes, &mut found);
    found
}

fn accent_of(color: Option<&str>) -> u32 {
    color.and_then(tree::group_hex).unwrap_or(REMOTE_ACCENT)
}

/// The remote's name in its colour: text, 8 % fill, 25 % border.
fn remote_pill(name: &str, color: Option<&str>, size: f32) -> AnyElement {
    let known = color.and_then(tree::group_hex);
    let (fg, bg, border) = match known {
        Some(hex) => {
            let c = theme::rgb(hex);
            (c, theme::alpha(c, 0.08), theme::alpha(c, 0.25))
        }
        // `text-zinc-400 bg-surface-light border-border` for an unknown colour.
        None => (theme::zinc_400(), theme::surface_light(), theme::border()),
    };
    div()
        .flex_none()
        .px(px(4.))
        .py(px(2.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(size))
        .line_height(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(name.to_uppercase())
        .into_any_element()
}

/// The remote a synthetic group id belongs to (`remoteOfGroupKey`).
pub(crate) fn remote_of_group_key(id: &str) -> Option<&str> {
    let rest = id.strip_prefix(REMOTE_GROUP_PREFIX)?;
    rest.split_once(':').map(|(r, _)| r)
}

/// `mergeRemoteGroups`: local groups as they are, each remote's folded in by
/// normalised top-level name, the rest under `rmt:<remote>:<group>`.
pub(crate) fn merge_remote_groups(
    groups: &HashMap<String, Group>,
    map: &HashMap<String, String>,
    remotes: &[(&str, &Prefs)],
    local_session_ids: &HashSet<&str>,
) -> (HashMap<String, Group>, HashMap<String, String>) {
    let mut remotes: Vec<(&str, &Prefs)> = remotes.to_vec();
    remotes.sort_by(|a, b| a.0.cmp(b.0));
    let mut out_groups = groups.clone();
    let mut out_map = map.clone();

    // `localGroupsByName`: top-level only; the busiest wins, then the lower id.
    let mut members: HashMap<&str, usize> = HashMap::new();
    for g in map.values() {
        *members.entry(g.as_str()).or_default() += 1;
    }
    let mut by_name: HashMap<String, String> = HashMap::new();
    for g in groups.values().filter(|g| g.parent_id.is_none()) {
        let key = g.name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let replace = match by_name.get(&key) {
            None => true,
            Some(cur) => {
                let (a, b) = (members.get(cur.as_str()).copied().unwrap_or(0), members.get(g.id.as_str()).copied().unwrap_or(0));
                b > a || (b == a && g.id < *cur)
            }
        };
        if replace {
            by_name.insert(key, g.id.clone());
        }
    }

    let mut alias: HashMap<(String, String), String> = HashMap::new();
    for (rid, prefs) in &remotes {
        let mut list: Vec<&Group> = prefs.groups.values().collect();
        list.sort_by_key(|g| g.index);
        for g in list {
            let k = (rid.to_string(), g.id.clone());
            if groups.contains_key(&g.id) {
                alias.insert(k, g.id.clone());
                continue;
            }
            let key = g.name.trim().to_lowercase();
            if g.parent_id.is_none() && !key.is_empty() {
                if let Some(local) = by_name.get(&key) {
                    alias.insert(k, local.clone());
                    continue;
                }
            }
            let synthetic = format!("{REMOTE_GROUP_PREFIX}{rid}:{}", g.id);
            if g.parent_id.is_none() && !key.is_empty() {
                by_name.insert(key, synthetic.clone());
            }
            alias.insert(k, synthetic);
        }
    }
    let base = groups.values().map(|g| g.index + 1).max().unwrap_or(0);
    for (n, (rid, prefs)) in remotes.iter().enumerate() {
        for g in prefs.groups.values() {
            let id = alias[&(rid.to_string(), g.id.clone())].clone();
            if !id.starts_with(REMOTE_GROUP_PREFIX) {
                continue;
            }
            let parent = g.parent_id.as_ref().and_then(|p| alias.get(&(rid.to_string(), p.clone())).cloned());
            out_groups.insert(id.clone(), Group { id, parent_id: parent, index: base + n * 10_000 + g.index, ..g.clone() });
        }
    }
    for (rid, prefs) in &remotes {
        for (sid, gid) in &prefs.map {
            if local_session_ids.contains(sid.as_str()) || out_map.contains_key(sid) {
                continue;
            }
            if let Some(id) = alias.get(&(rid.to_string(), gid.clone())) {
                out_map.insert(sid.clone(), id.clone());
            }
        }
    }
    (out_groups, out_map)
}

/// Follows `/remote-tunnels/events` (server-sent events) for as long as the
/// UI lives, reconnecting with the same backoff as `followTunnelStatus`.
fn follow_tunnel_status(port: u16, tx: async_channel::Sender<TunnelEvent>) {
    let mut delay = Duration::from_secs(1);
    while !tx.is_closed() {
        match ureq::get(format!("http://localhost:{port}/remote-tunnels/events")).call() {
            Ok(res) => {
                delay = Duration::from_secs(1);
                let reader = BufReader::new(res.into_body().into_reader());
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    let Some(data) = line.strip_prefix("data:") else { continue };
                    if let Ok(ev) = serde_json::from_str::<TunnelEvent>(data.trim()) {
                        if tx.send_blocking(ev).is_err() {
                            return;
                        }
                    }
                }
            }
            Err(e) => eprintln!("codiby: tunnel status stream: {e}"),
        }
        std::thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_secs(15));
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// True when a newly broadcast real session `real` corresponds to an in-flight
/// optimistic placeholder `pending` whose `POST /sessions` has not returned yet.
pub(crate) fn pending_matches_real(pending: &SessionInfo, real: &SessionInfo) -> bool {
    if real.status == "archived" {
        return false;
    }
    if real.remote_id != pending.remote_id || real.provider != pending.provider {
        return false;
    }
    if !pending.cwd.is_empty() {
        real.cwd == pending.cwd
    } else {
        real.disposable_ttl_ms.is_some()
    }
}

/// Merges local sessions, remote sessions, and optimistic pending placeholders
/// into a single deduplicated sidebar list. Real sessions that arrived via WS
/// before their `POST /sessions` HTTP response returned are suppressed 1-to-1
/// against matching pending placeholders so a single click never renders two rows.
pub(crate) fn merge_session_rows(
    local: &[SessionInfo],
    remotes: &[&[SessionInfo]],
    deleting: &HashSet<String>,
    pending: &[SessionInfo],
    pending_baseline: &HashMap<String, HashSet<String>>,
) -> Vec<SessionInfo> {
    let mut real: Vec<SessionInfo> = local.iter().filter(|s| !deleting.contains(&s.id)).cloned().collect();
    let mut seen: HashSet<String> = real.iter().map(|s| s.id.clone()).collect();
    for list in remotes {
        for s in *list {
            if !deleting.contains(&s.id) && seen.insert(s.id.clone()) {
                real.push(s.clone());
            }
        }
    }

    let mut suppressed: HashSet<String> = HashSet::new();
    for p in pending {
        let Some(baseline) = pending_baseline.get(&p.id) else {
            continue;
        };
        if let Some(matched) = real.iter().find(|s| {
            !baseline.contains(&s.id) && !suppressed.contains(&s.id) && pending_matches_real(p, s)
        }) {
            suppressed.insert(matched.id.clone());
        }
    }

    let mut out: Vec<SessionInfo> = real.into_iter().filter(|s| !suppressed.contains(&s.id)).collect();
    let mut out_ids: HashSet<String> = out.iter().map(|s| s.id.clone()).collect();
    out.extend(pending.iter().filter(|p| out_ids.insert(p.id.clone())).cloned());
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use serde_json::{Value, json};

    use super::{merge_remote_groups, merge_session_rows, remote_of_group_key};
    use crate::api::SessionInfo;
    use crate::tree::{self, Hosts, Prefs};

    fn prefs(v: &str) -> Prefs {
        Prefs::parse(&serde_json::from_str::<Value>(v).unwrap())
    }

    #[test]
    fn folds_remote_groups_by_name_and_keeps_the_rest_synthetic() {
        let local = prefs(r#"{
            "tabGroups": {"L1": {"name": "Codiby"}},
            "tabGroupMap": {"a": "L1", "main-session": "L1"}
        }"#);
        let remote = prefs(r#"{
            "tabGroups": {"R1": {"name": " codiby "}, "R2": {"name": "vtb"}, "R3": {"name": "api", "parentId": "R2"}},
            "tabGroupMap": {"x": "R1", "y": "R3", "main-session": "R2", "a": "R2"}
        }"#);
        let local_ids: HashSet<&str> = ["a", "main-session"].into_iter().collect();
        let (groups, map) = merge_remote_groups(&local.groups, &local.map, &[("rmt_1", &remote)], &local_ids);
        assert_eq!(map["x"], "L1");
        assert_eq!(map["y"], "rmt:rmt_1:R3");
        assert_eq!(groups["rmt:rmt_1:R3"].parent_id.as_deref(), Some("rmt:rmt_1:R2"));
        assert!(!groups.contains_key("rmt:rmt_1:R1"));
        // Local placements and local ids win.
        assert_eq!(map["a"], "L1");
        assert_eq!(map["main-session"], "L1");
        assert_eq!(remote_of_group_key("rmt:rmt_1:R3"), Some("rmt_1"));
        assert_eq!(remote_of_group_key("L1"), None);
    }

    #[test]
    fn project_folders_match_sessions_on_their_own_host() {
        let mut p = prefs(r#"{
            "projects": {"p1": {"name": "Codiby", "folders": [
                {"path": "/Users/me/code", "hostId": "host_mac"},
                {"path": "/home/me/vtb", "hostId": "host_pc"}
            ]}}
        }"#);
        p.hosts = Hosts { local: Some("host_mac".into()), remotes: [("rmt_1".to_owned(), "host_pc".to_owned())].into() };
        let s = |id: &str, cwd: &str, remote: Option<&str>| -> SessionInfo {
            let mut v: SessionInfo = serde_json::from_value(json!({"id": id, "name": id, "cwd": cwd, "status": "open"})).unwrap();
            v.remote_id = remote.map(str::to_owned);
            v
        };
        let sessions = vec![
            s("l", "/Users/me/code/x", None),
            s("r", "/home/me/vtb", Some("rmt_1")),
            // Right path, wrong host.
            s("w", "/home/me/vtb", None),
        ];
        let secs = tree::sections(&p, &sessions);
        assert_eq!(secs[0].name, "Codiby");
        assert_eq!(secs[0].count, 2);
        assert_eq!(secs[1].count, 1);
    }

    fn sess(id: &str, cwd: &str, provider: &str, remote: Option<&str>) -> SessionInfo {
        let mut v: SessionInfo = serde_json::from_value(json!({
            "id": id,
            "name": id,
            "cwd": cwd,
            "status": "open",
            "provider": provider,
        }))
        .unwrap();
        v.remote_id = remote.map(str::to_owned);
        v
    }

    #[test]
    fn suppresses_ws_created_session_while_instant_placeholder_is_pending() {
        let existing = sess("existing-1", "/Users/jovaz/src/up", "antigravity", None);
        let arrived = sess("new-real-1", "/Users/jovaz/src/up", "antigravity", None);
        let placeholder = sess("pending:instant:abc", "/Users/jovaz/src/up", "antigravity", None);

        let mut baseline = HashMap::new();
        baseline.insert(placeholder.id.clone(), HashSet::from([existing.id.clone()]));

        // Bridge broadcasts `new-real-1` over WS before POST /sessions returns:
        // existing session stays, `new-real-1` is suppressed while placeholder is active.
        let rows = merge_session_rows(
            &[existing.clone(), arrived.clone()],
            &[],
            &HashSet::new(),
            &[placeholder.clone()],
            &baseline,
        );
        let ids: Vec<&str> = rows.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["existing-1", "pending:instant:abc"]);

        // Once POST /sessions finishes and the placeholder is cleared, `new-real-1` appears.
        let rows_after = merge_session_rows(
            &[existing, arrived],
            &[],
            &HashSet::new(),
            &[],
            &HashMap::new(),
        );
        let ids_after: Vec<&str> = rows_after.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids_after, vec!["existing-1", "new-real-1"]);
    }

    #[test]
    fn concurrent_pending_sessions_suppress_one_to_one_and_keep_resolved_row() {
        let p1 = sess("pending:instant:1", "/Users/jovaz/src/up", "antigravity", None);
        let p2 = sess("pending:instant:2", "/Users/jovaz/src/up", "antigravity", None);
        let s1 = sess("real-1", "/Users/jovaz/src/up", "antigravity", None);

        let mut baseline = HashMap::new();
        baseline.insert(p1.id.clone(), HashSet::new());
        baseline.insert(p2.id.clone(), HashSet::new());

        // S1 arrives while both P1 and P2 are pending: only 2 rows total (P1, P2).
        let rows = merge_session_rows(&[s1.clone()], &[], &HashSet::new(), &[p1.clone(), p2.clone()], &baseline);
        let ids: Vec<&str> = rows.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["pending:instant:1", "pending:instant:2"]);

        // P1 resolves to S1 and records S1 in P2's baseline: S1 + P2 both show.
        baseline.remove(&p1.id);
        baseline.get_mut(&p2.id).unwrap().insert(s1.id.clone());
        let rows_after = merge_session_rows(&[s1], &[], &HashSet::new(), &[p2], &baseline);
        let ids_after: Vec<&str> = rows_after.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids_after, vec!["real-1", "pending:instant:2"]);
    }
}
