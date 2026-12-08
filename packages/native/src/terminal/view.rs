//! Terminal pane beside the chat (the web's expanded Terminals dock: tab
//! strip + xterm body), the collapsed "Terminals" bar under the composer,
//! and the inline bubble for `isTerminal` chat messages.

use std::cell::RefCell;
use std::collections::HashMap;

use codiby_terminal::{Emu, Run};
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{TermInfo, terminal_theme};
use crate::dock::{CardDrag, CardKind, DragGhost, DragKind, Slot, TermDrag};
use crate::api::ChatMessage;
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

// Colours the dock uses (Tailwind classes noted), local to this module.
fn violet_500() -> Rgba { rgb(0x8b5cf6) }
fn emerald_300() -> Rgba { rgb(0x5ee9b5) }
fn amber_400() -> Rgba { rgb(0xfbbf24) }
fn green_400() -> Rgba { rgb(0x4ade80) }
fn red_400() -> Rgba { rgb(0xf87171) }
/// Collapsed bar: `linear-gradient(180deg,#141519,#101113)`, flattened.
fn bar_bg() -> Rgba { rgb(0x121316) }
/// The terminal canvas (`DARK_TERM_THEME.background`).
fn term_bg() -> Rgba { rgb(codiby_terminal::Palette::default().background) }

impl CodibyApp {
    /// Renders the terminal pane: as a responsive bottom sheet when inside a
    /// Dia split view (`as_sheet == true`), or as the standard side pane in
    /// normal single-session mode (`as_sheet == false`).
    #[allow(dead_code)]
    pub(crate) fn render_terminal_pane(&mut self, sid: &str, as_sheet: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ensure_terminals(sid, cx);
        if !self.terminals.open.contains(sid) {
            return None;
        }
        let shells = self.terminals.lists.get(sid).cloned().unwrap_or_default();
        let active = self.terminals.active.get(sid).cloned().filter(|a| shells.iter().any(|s| &s.proc_id == a));
        let detached = active.as_ref().is_some_and(|a| self.terminals.detached.contains_key(a));
        let live_view = active.as_ref().filter(|_| !detached).and_then(|a| self.live_terminal(a)).map(|l| l.view.clone());
        if let Some(v) = live_view.as_ref().filter(|_| self.terminals.want_focus) {
            self.terminals.want_focus = false;
            window.focus(&v.focus_handle(cx), cx);
        }
        let focused = live_view.as_ref().is_some_and(|v| v.focus_handle(cx).contains_focused(window, cx));

        let mut strip = div().id("term-tabs").flex_1().min_w_0().flex().items_stretch().h_full().overflow_x_scroll();
        for sh in &shells {
            strip = strip.child(self.render_term_tab(sid, sh, active.as_deref() == Some(sh.proc_id.as_str()), cx));
        }
        let sid_new = sid.to_owned();
        let sid_hide = sid.to_owned();
        let sid_scrim = sid.to_owned();
        let pop = active.clone().filter(|_| !detached).map(|pid| {
            let sid = sid.to_owned();
            tool_button("term-pop-out", cx)
                .w(px(24.))
                .justify_center()
                .child(icon(IconName::SquareArrowOutUpRight, 12., theme::zinc_400()))
                .tooltip(|window, cx| Tooltip::new("Open in new window").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.detach_terminal(&sid, &pid, cx)))
        });
        let header = div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::alpha(theme::surface(), 0.4))
            .child(strip)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .px(px(6.))
                    .child(
                        tool_button("term-new", cx)
                            .px(px(8.))
                            .gap(px(4.))
                            .text_size(px(11.))
                            .text_color(theme::zinc_300())
                            .child(icon(IconName::Plus, 12., theme::zinc_300()))
                            .child("new")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                                let cwd = if cwd.is_empty() { "/".to_owned() } else { cwd };
                                this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                                this.focus_terminal(window, cx);
                            })),
                    )
                    .children(pop)
                    .child(div().size(px(4.)).mx(px(4.)).rounded_full().bg(theme::zinc_700()))
                    .child(
                        tool_button("term-hide", cx)
                            .w(px(24.))
                            .justify_center()
                            .child(icon(if as_sheet { IconName::X } else { IconName::PanelRightClose }, 13., theme::zinc_400()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.terminals.open.remove(&sid_hide);
                                cx.notify();
                            })),
                    ),
            );

        let grid = self.terminals.grid.clone();
        let measure = canvas(|_, _, _| (), move |bounds, _, window, _| {
            if let Some(size) = codiby_terminal::grid_size(bounds, &terminal_theme(), window) {
                grid.set(Some(size));
            }
        })
        .absolute()
        .size_full();
        let body = match (live_view, active.filter(|_| detached)) {
            (Some(view), _) => div().flex_1().min_h_0().relative().child(measure).child(view).into_any_element(),
            (None, Some(pid)) => self.render_detached_placeholder(sid, &pid, cx).child(measure).into_any_element(),
            (None, None) => {
                let sid_new = sid.to_owned();
                div()
                    .flex_1()
                    .relative()
                    .child(measure)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .text_color(theme::zinc_500())
                    .child(if shells.is_empty() { "No terminals open." } else { "Select a terminal." })
                    .when(shells.is_empty(), |d| {
                        d.child(
                            pill_button("term-empty-new", IconName::Plus, "New shell").on_click(cx.listener(move |this, _, window, cx| {
                                let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                                this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                                this.focus_terminal(window, cx);
                            })),
                        )
                    })
                    .into_any_element()
            }
        };

        if !as_sheet {
            return Some(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(term_bg())
                    .border_t_2()
                    .border_color(if focused { theme::alpha(theme::blue_400(), 0.6) } else { gpui_kit::transparent_black().into() })
                    .child(header)
                    .child(body)
                    .into_any_element(),
            );
        }

        let light = theme::is_light();
        let p = self.layout.sheet_anim.clamp(0.05, 1.);
        let sheet = div()
            .id("term-bottom-sheet")
            .w_full()
            .min_w_0()
            .h(relative(0.56 * p))
            .when(p >= 0.99, |d| d.min_h(px(240.)).max_h(px(540.)))
            .flex_none()
            .flex()
            .flex_col()
            .rounded_t(px(16.))
            .overflow_hidden()
            .bg(term_bg())
            .border_t_1()
            .border_l_1()
            .border_r_1()
            .border_color(if focused { theme::alpha(theme::blue_400(), 0.65) } else { theme::border_light() })
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., if light { 0.20 } else { 0.58 }),
                offset: point(px(0.), px(-8.)),
                blur_radius: px(24.),
                spread_radius: px(-4.),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(14.))
                    .flex_none()
                    .w_full()
                    .bg(theme::alpha(theme::surface(), 0.4))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(36.)).h(px(4.)).rounded_full().bg(theme::zinc_600())),
            )
            .child(header)
            .child(body);

        Some(
            div()
                .id("term-bottom-sheet-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .id("term-bottom-sheet-scrim")
                        .flex_1()
                        .min_h(px(48.))
                        .w_full()
                        .bg(hsla(0., 0., 0., (if light { 0.20 } else { 0.44 }) * p))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.terminals.open.remove(&sid_scrim);
                                cx.notify();
                            }),
                        ),
                )
                .child(sheet)
                .into_any_element(),
        )
    }

    /// The pane while its terminal lives in another window.
    fn render_detached_placeholder(&self, sid: &str, pid: &str, cx: &mut Context<Self>) -> Div {
        let (sid_show, pid_show, pid_dock) = (sid.to_owned(), pid.to_owned(), pid.to_owned());
        div()
            .flex_1()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(icon(IconName::AppWindow, 22., theme::zinc_600()))
            .child(div().text_size(px(12.)).text_color(theme::zinc_500()).child("This terminal is open in its own window."))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(pill_button("term-show-window", IconName::SquareArrowOutUpRight, "Show window").on_click(cx.listener(
                        move |this, _, _, cx| this.detach_terminal(&sid_show, &pid_show, cx),
                    )))
                    .child(pill_button("term-dock-here", IconName::ArrowDownToLine, "Dock here").on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.dock_terminal(&pid_dock, cx);
                            this.focus_terminal(window, cx);
                        },
                    ))),
            )
    }

    fn render_term_tab(&self, sid: &str, sh: &TermInfo, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let running = sh.exit_code.is_none();
        let detached = self.terminals.detached.contains_key(&sh.proc_id);
        let dot = if running { theme::emerald_400() } else if sh.exit_code == Some(0) { theme::zinc_600() } else { red_400() };
        let name: String = self.terminal_label(sh).chars().take(24).collect();
        let renaming = self.terminals.renaming.as_ref().filter(|r| r.proc_id == sh.proc_id).map(|r| r.input.clone());
        let (sid_a, pid_a) = (sid.to_owned(), sh.proc_id.clone());
        let (sid_x, pid_x) = (sid.to_owned(), sh.proc_id.clone());
        let (sid_r, pid_r) = (sid.to_owned(), sh.proc_id.clone());
        let group = SharedString::from(format!("term-tab-{}", sh.proc_id));
        let label = match renaming {
            Some(input) => div()
                .w(px(140.))
                .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.finish_rename_terminal(&sid_r, &pid_r, None, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&input).appearance(false).p_0().text_size(px(12.)).text_color(theme::zinc_100()))
                .into_any_element(),
            None => div().min_w_0().truncate().child(name).into_any_element(),
        };
        div()
            .id(SharedString::from(format!("term-tab-{}", sh.proc_id)))
            .group(group.clone())
            .relative()
            .h_full()
            .max_w(px(220.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .text_color(if active { theme::zinc_100() } else if running { theme::zinc_400() } else { theme::zinc_500() })
            .when(active, |d| d.bg(theme::alpha(violet_500(), 0.07)))
            .when(!active, |d| d.hover(|s| s.bg(theme::alpha(gpui_kit::white().into(), 0.02)).text_color(theme::zinc_100())))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    this.start_rename_terminal(&sid_a, &pid_a, window, cx);
                    return;
                }
                this.show_terminal(&sid_a, &pid_a, cx);
                if this.terminals.detached.contains_key(&pid_a) {
                    this.detach_terminal(&sid_a, &pid_a, cx);
                } else {
                    this.focus_terminal(window, cx);
                }
            }))
            .child(if detached {
                icon(IconName::AppWindow, 12., if running { theme::emerald_400() } else { theme::zinc_500() }).into_any_element()
            } else {
                div().size(px(8.)).flex_none().rounded_full().bg(dot).into_any_element()
            })
            .child(label)
            .child(
                div()
                    .id(SharedString::from(format!("term-kill-{}", sh.proc_id)))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .when(active, |d| d.visible())
                    .hover(|s| s.bg(theme::alpha(red_400(), 0.1)))
                    .child(icon(IconName::X, 12., theme::zinc_500()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.kill_terminal(&sid_x, &pid_x, cx);
                    })),
            )
            .when(active, |d| d.child(div().absolute().bottom_0().left_0().right_0().h(px(2.)).bg(violet_500())))
    }

    /// The collapsed dock under the composer: shown while the session has
    /// terminals but the pane is closed.
    pub(crate) fn render_terminals_bar(&self, sid: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Outside a split the side rail's Terminal button stands in for it.
        if self.active_split_group().is_none() || self.terminals.open.contains(sid) {
            return None;
        }
        let shells = self.terminals.lists.get(sid).filter(|l| !l.is_empty())?;
        let running: Vec<&TermInfo> = shells.iter().filter(|s| s.exit_code.is_none()).collect();
        let idle = shells.len() - running.len();
        let summary = if idle > 0 { format!("{} running · {idle} idle", running.len()) } else { format!("{} running", running.len()) };
        let mut chips = div().flex().items_center().gap(px(6.)).ml(px(4.));
        for s in running.iter().rev().take(4).rev() {
            let label: String = s.label().chars().take(14).collect();
            chips = chips.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(theme::alpha(theme::emerald_500(), 0.1))
                    .border_1()
                    .border_color(theme::alpha(theme::emerald_500(), 0.3))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(10.))
                    .text_color(emerald_300())
                    .child(div().size(px(4.)).rounded_full().bg(theme::emerald_400()))
                    .child(label),
            );
        }
        let sid_open = sid.to_owned();
        let sid_new = sid.to_owned();
        Some(
            div()
                .mx(px(6.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(12.))
                .border_1()
                .border_color(theme::border())
                .bg(bar_bg())
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .id("term-bar-open")
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.active_split_group().is_some() {
                                this.right.drawer = None;
                            }
                            let target = this
                                .terminals
                                .active
                                .get(&sid_open)
                                .cloned()
                                .or_else(|| this.terminals.lists.get(&sid_open).and_then(|l| l.last()).map(|t| t.proc_id.clone()));
                            match target {
                                Some(p) => this.show_terminal(&sid_open, &p, cx),
                                None => {
                                    this.terminals.open.insert(sid_open.clone());
                                }
                            }
                            this.focus_terminal(window, cx);
                            cx.notify();
                        }))
                        .child(icon(IconName::Terminal, 14., theme::emerald_400()))
                        .child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_300()).child("Terminals"))
                        .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(summary))
                        .child(chips),
                )
                .child(
                    tool_button("term-bar-new", cx)
                        .px(px(8.))
                        .gap(px(4.))
                        .text_size(px(10.5))
                        .text_color(theme::zinc_300())
                        .child(icon(IconName::Plus, 12., theme::zinc_300()))
                        .child("new")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.active_split_group().is_some() {
                                this.right.drawer = None;
                            }
                            let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                            this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                            this.focus_terminal(window, cx);
                        })),
                )
                .into_any_element(),
        )
    }
}

impl CodibyApp {
    /// Renders just the body of a single terminal tab (`pid`) inside a unified
    /// dock pane (measuring grid size, focusing when requested, or showing the
    /// detached-window placeholder).
    pub(crate) fn render_term_body(&mut self, sid: &str, pid: &str, slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_terminals(sid, cx);
        self.ensure_live(sid, pid, cx);
        let detached = self.terminals.detached.contains_key(pid);
        let live_view = (!detached).then(|| self.live_terminal(pid).map(|l| l.view.clone())).flatten();
        if slot == Slot::Panel {
            if let Some(v) = live_view.as_ref().filter(|_| self.terminals.want_focus) {
                self.terminals.want_focus = false;
                window.focus(&v.focus_handle(cx), cx);
            }
        }
        let grid = self.terminals.grid.clone();
        let measure = canvas(|_, _, _| (), move |bounds, _, window, _| {
            if let Some(size) = codiby_terminal::grid_size(bounds, &terminal_theme(), window) {
                grid.set(Some(size));
            }
        })
        .absolute()
        .size_full();
        match (live_view, detached) {
            (Some(view), _) => div().flex_1().min_h_0().relative().child(measure).child(view).into_any_element(),
            (None, true) => self.render_detached_placeholder(sid, pid, cx).child(measure).into_any_element(),
            (None, false) => div().flex_1().min_h_0().relative().child(measure).into_any_element(),
        }
    }

    /// A terminal card of the session view: pill tabs (draggable between
    /// cards), a `+` pill, and the active terminal of `slot` filling the rest.
    /// `None` when the slot has nothing to show.
    #[allow(dead_code)]
    pub(crate) fn render_term_card(&mut self, sid: &str, slot: Slot, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ensure_terminals(sid, cx);
        let shells = self.slot_terms(sid, slot);
        match slot {
            Slot::Panel if !self.terminals.open.contains(sid) => return None,
            Slot::Panel if shells.is_empty() && !self.slot_terms(sid, Slot::Below).is_empty() => return None,
            Slot::Below if shells.is_empty() => return None,
            _ => {}
        }
        let active = self.slot_active(sid, slot);
        if let Some(pid) = active.as_deref() {
            self.ensure_live(sid, pid, cx);
        }
        let detached = active.as_ref().is_some_and(|a| self.terminals.detached.contains_key(a));
        let live_view = active.as_ref().filter(|_| !detached).and_then(|a| self.live_terminal(a)).map(|l| l.view.clone());
        if slot == Slot::Panel {
            if let Some(v) = live_view.as_ref().filter(|_| self.terminals.want_focus) {
                self.terminals.want_focus = false;
                window.focus(&v.focus_handle(cx), cx);
            }
        }

        let mut strip = div().id(SharedString::from(format!("term-pills-{slot:?}"))).flex_1().min_w_0().h_full().flex().items_center().gap(px(2.)).overflow_x_scroll();
        for sh in &shells {
            strip = strip.child(self.render_term_pill(sid, slot, sh, active.as_deref() == Some(sh.proc_id.as_str()), cx));
        }
        let sid_new = sid.to_owned();
        strip = strip.child(
            crate::ui::pill_tab(SharedString::from(format!("term-new-{slot:?}")), false)
                .px(px(7.))
                .child(icon(IconName::Plus, 13., theme::ink_muted()))
                .tooltip(|window, cx| Tooltip::new("New terminal").build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                    let cwd = if cwd.is_empty() { "/".to_owned() } else { cwd };
                    if slot == Slot::Below {
                        this.dock.spawn_below.insert(sid_new.clone());
                    }
                    this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                    this.focus_terminal(window, cx);
                })),
        );
        // Dropping a tab on the bar's empty part moves it to the end of this card;
        // dragging the bar itself relocates the entire Terminals card freely.
        let sid_drop = sid.to_owned();
        let sid_close = sid.to_owned();
        let card_drag = CardDrag {
            sid: sid.to_owned(),
            kind: CardKind::Terminal,
            from: Some(slot),
            label: "Terminals".to_owned(),
            dot: theme::card_green(),
        };
        let flag = self.dock.drag_kind.clone();
        let close_card = (slot == Slot::Panel).then(|| {
            crate::ui::bar_icon_button("term-card-close", IconName::X, true)
                .tooltip(|window, cx| Tooltip::new("Close terminal panel").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.terminals.open.remove(&sid_close);
                    this.terminals.active.remove(&sid_close);
                    cx.notify();
                }))
        });
        let bar = div()
            .id(SharedString::from(format!("term-bar-{slot:?}")))
            .h(px(crate::ui::CARD_BAR_H))
            .flex_none()
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_grab()
            .on_drag(card_drag, move |d, _, _, cx| {
                flag.set(DragKind::Card(CardKind::Terminal));
                let (label, dot) = (d.label.clone(), d.dot);
                cx.new(move |_| DragGhost { label, dot })
            })
            .drag_over::<TermDrag>(|s, _, _, _| s.bg(theme::alpha(theme::amber(), 0.06)))
            .on_drop(cx.listener(move |this, d: &TermDrag, _, cx| {
                if d.sid == sid_drop {
                    this.move_term(&d.sid, &d.pid, slot, None, cx);
                }
            }))
            .child(strip)
            .children(close_card)
            .when(slot == Slot::Panel, |d| d.child(div().w(px(30.)).flex_none()));

        let grid = self.terminals.grid.clone();
        let measure = canvas(|_, _, _| (), move |bounds, _, window, _| {
            if let Some(size) = codiby_terminal::grid_size(bounds, &terminal_theme(), window) {
                grid.set(Some(size));
            }
        })
        .absolute()
        .size_full();
        let body = match (live_view, active.filter(|_| detached)) {
            (Some(view), _) => div().flex_1().min_h_0().relative().child(measure).child(view).into_any_element(),
            (None, Some(pid)) => self.render_detached_placeholder(sid, &pid, cx).child(measure).into_any_element(),
            (None, None) => {
                let sid_new = sid.to_owned();
                div()
                    .flex_1()
                    .relative()
                    .child(measure)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .text_color(theme::ink_muted())
                    .child("No terminals open.")
                    .child(
                        pill_button("term-empty-new", IconName::Plus, "New shell").on_click(cx.listener(move |this, _, window, cx| {
                            let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                            this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                            this.focus_terminal(window, cx);
                        })),
                    )
                    .into_any_element()
            }
        };
        Some(
            crate::ui::card(theme::card_bg())
                .size_full()
                .child(bar)
                .child(body)
                .into_any_element(),
        )
    }

    /// A pill tab: status dot, name, × on the active one or on hover. Drags
    /// to reorder or to move to the other card; double click renames.
    fn render_term_pill(&self, sid: &str, slot: Slot, sh: &TermInfo, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let running = sh.exit_code.is_none();
        let detached = self.terminals.detached.contains_key(&sh.proc_id);
        let dot = if running { theme::card_green() } else if sh.exit_code == Some(0) { theme::ink_muted() } else { theme::card_red() };
        let name: String = self.terminal_label(sh).chars().take(24).collect();
        let renaming = self.terminals.renaming.as_ref().filter(|r| r.proc_id == sh.proc_id).map(|r| r.input.clone());
        let (sid_a, pid_a) = (sid.to_owned(), sh.proc_id.clone());
        let (sid_x, pid_x) = (sid.to_owned(), sh.proc_id.clone());
        let (sid_r, pid_r) = (sid.to_owned(), sh.proc_id.clone());
        let (sid_d, pid_d) = (sid.to_owned(), sh.proc_id.clone());
        let group = SharedString::from(format!("term-pill-{}", sh.proc_id));
        let label = match renaming {
            Some(input) => div()
                .w(px(130.))
                .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.finish_rename_terminal(&sid_r, &pid_r, None, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&input).appearance(false).p_0().text_size(px(12.)).text_color(theme::ink()))
                .into_any_element(),
            None => div().min_w_0().truncate().child(name.clone()).into_any_element(),
        };
        let drag = TermDrag { sid: sid.to_owned(), pid: sh.proc_id.clone(), label: name };
        let flag = self.dock.drag_kind.clone();
        crate::ui::pill_tab(SharedString::from(format!("term-pill-{}", sh.proc_id)), active)
            .group(group.clone())
            .max_w(px(200.))
            .pr(px(6.))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    this.start_rename_terminal(&sid_a, &pid_a, window, cx);
                    return;
                }
                this.activate_term(&sid_a, &pid_a, slot, cx);
                if this.terminals.detached.contains_key(&pid_a) {
                    this.detach_terminal(&sid_a, &pid_a, cx);
                } else if slot == Slot::Panel {
                    this.focus_terminal(window, cx);
                } else if let Some(v) = this.live_terminal(&pid_a).map(|l| l.view.clone()) {
                    window.focus(&v.focus_handle(cx), cx);
                }
            }))
            .on_drag(drag, move |d, _, _, cx| {
                flag.set(DragKind::Term);
                let label = d.label.clone();
                cx.new(move |_| DragGhost { label, dot: theme::card_green() })
            })
            .drag_over::<TermDrag>(|s, _, _, _| s.border_color(theme::amber_edge()))
            .on_drop(cx.listener(move |this, d: &TermDrag, _, cx| {
                cx.stop_propagation();
                if d.sid == sid_d && d.pid != pid_d {
                    this.move_term(&d.sid, &d.pid, slot, Some(&pid_d), cx);
                }
            }))
            .child(if detached {
                icon(IconName::AppWindow, 11., if running { theme::card_green() } else { theme::ink_muted() }).into_any_element()
            } else {
                div().size(px(6.)).flex_none().rounded_full().bg(dot).into_any_element()
            })
            .child(label)
            .child(
                div()
                    .id(SharedString::from(format!("term-pill-x-{}", sh.proc_id)))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .when(active, |d| d.visible())
                    .hover(|s| s.bg(theme::alpha(theme::card_red(), 0.12)))
                    .child(icon(IconName::X, 11., theme::ink_muted()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.kill_terminal(&sid_x, &pid_x, cx);
                    })),
            )
    }
}

fn tool_button(id: &'static str, _cx: &mut Context<CodibyApp>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_light()))
}

/// The violet outlined button of the empty pane (`New shell`).
fn pill_button(id: &'static str, glyph: IconName, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme::alpha(violet_500(), 0.4))
        .bg(theme::alpha(violet_500(), 0.1))
        .text_size(px(11.5))
        .text_color(rgb(0xddd6fe))
        .cursor_pointer()
        .hover(|s| s.bg(theme::alpha(violet_500(), 0.2)))
        .child(icon(glyph, 12., rgb(0xddd6fe)))
        .child(label)
}

// ── Inline chat bubble (`TerminalBubble` in MessageBubble.tsx) ─────────────

thread_local! {
    /// message id → (content length, emulated rows). Output only grows, so
    /// the length is enough to know when to re-run the emulator.
    static BUBBLES: RefCell<HashMap<String, (usize, Vec<Vec<Run>>)>> = RefCell::new(HashMap::new());
}

const BUBBLE_COLS: u16 = 160;
const BUBBLE_MAX_LINES: usize = 400;

fn bubble_rows(id: &str, content: &str) -> Vec<Vec<Run>> {
    BUBBLES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((len, rows)) = cache.get(id) {
            if *len == content.len() {
                return rows.clone();
            }
        }
        // Piped (non-PTY) output has bare newlines; give them a carriage return.
        let text = content.replace("\r\n", "\n").replace('\n', "\r\n");
        let lines = text.matches('\n').count() + 1;
        let mut e = Emu::new(BUBBLE_COLS, lines.clamp(1, BUBBLE_MAX_LINES) as u16, 0);
        e.feed(text.as_bytes());
        let mut rows = e.rows(&codiby_terminal::Palette::default());
        for r in &mut rows {
            while r.last().is_some_and(|x| x.bg.is_none() && x.text.trim().is_empty()) {
                r.pop();
            }
        }
        while rows.last().is_some_and(|r| r.is_empty()) {
            rows.pop();
        }
        cache.insert(id.to_owned(), (content.len(), rows.clone()));
        rows
    })
}

/// Agent-run terminals (`isManagedTerminal`) render inline; other
/// `isTerminal` history stays hidden, as in the web chat.
pub(crate) fn render_terminal_bubble(m: &ChatMessage) -> Option<AnyElement> {
    if !m.is_managed_terminal {
        return None;
    }
    let running = m.exit_code.is_none() && !m.terminal_exited;
    let code = m.exit_code.or(m.terminal_exit_code);
    let content = m.text();
    let command = m.terminal_command.clone().or_else(|| m.terminal_name.clone()).unwrap_or_default();
    let mut body = div()
        .id(SharedString::from(format!("term-bubble-{}", m.id)))
        .max_h(px(256.))
        .overflow_y_scroll()
        .px(px(12.))
        .py(px(8.))
        .font_family(theme::FONT_MONO)
        .text_size(px(12.))
        .line_height(relative(1.375))
        .text_color(theme::zinc_400());
    if content.is_empty() {
        body = body.child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(if running { "Running..." } else { "" }));
    } else {
        let term_theme = terminal_theme();
        let palette = &term_theme.palette;
        for (i, runs) in bubble_rows(&m.id, &content).into_iter().enumerate() {
            let text: String = runs.iter().map(|r| r.text.as_str()).collect();
            if text.is_empty() {
                body = body.child(div().h(px(16.5)));
                continue;
            }
            let text_runs: Vec<TextRun> = runs
                .iter()
                .map(|r| {
                    let fg = if r.fg == palette.foreground { theme::zinc_400().into() } else { codiby_terminal::theme::hsla(r.fg) };
                    let mut t = codiby_terminal::text_run(r, fg, &term_theme);
                    t.background_color = r.bg.map(codiby_terminal::theme::hsla);
                    t
                })
                .collect();
            body = body.child(div().id(("term-line", i)).child(StyledText::new(text).with_runs(text_runs)));
        }
    }
    Some(
        div()
            .py(px(4.))
            .child(
                div()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme::border_light())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(12.))
                            .py(px(6.))
                            .bg(theme::surface_light())
                            .border_b_1()
                            .border_color(theme::border_light())
                            .child(icon(IconName::ChevronDown, 12., theme::zinc_500()))
                            .child(div().text_size(px(10.)).text_color(theme::zinc_500()).child("$"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(12.))
                                    .text_color(theme::zinc_200())
                                    .child(command),
                            )
                            .when(running, |d| d.child(div().size(px(6.)).rounded_full().bg(amber_400())))
                            .when_some(code.filter(|_| !running), |d, c| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(if c == 0 { green_400() } else { red_400() })
                                        .child(format!("exit {c}")),
                                )
                            }),
                    )
                    .child(body),
            )
            .into_any_element(),
    )
}
