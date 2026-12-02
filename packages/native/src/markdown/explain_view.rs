//! An ```explain block as a stepper (`components/Explain.tsx`, styles `.ex*`
//! in global.css): the goal pinned on top, a one-line rail of steps, a frame
//! as tall as the tallest step so the buttons never move, and decisions whose
//! pick goes back to the agent as an anchored message.

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::explain::{ExplainBlock, ExplainStep, answer_message, merge_explain, parse_explain, rewrite_message};
use super::inline::{mono, push_subset};
use super::text::{RichText, RunBuilder, Runs, SegStyle};
use super::{Ids, MdCtx, state};
use crate::theme;

/// The three ways an explanation fails, whatever it is about.
const REWRITE_MODES: [(&str, &str); 3] = [
    ("Give me an analogy", "Explain this with an analogy, no technical terms."),
    ("Show me the code", "Show me the actual code that does this."),
    ("Start from scratch", "Assume I do not know the terms and explain from scratch."),
];

fn ask() -> Rgba {
    rgb(0x7aa2f7)
}
fn ask_dim() -> Rgba {
    rgba(0x7aa2f71f)
}
fn acc() -> Rgba {
    rgb(0xc8956b)
}
fn acc_dim() -> Rgba {
    rgba(0xc8956b21)
}
fn done() -> Rgba {
    rgba(0x7ee78773)
}
fn hairline() -> Rgba {
    if theme::is_light() { rgb(0xd0d3d9) } else { theme::border_light() }
}

/// `.ex-code` / `.ex-strong` prose.
fn prose(text: &str) -> Runs {
    let mut b = RunBuilder::default();
    let code = SegStyle { font: Some(mono()), color: Some(theme::zinc_200().into()), pill: Some(theme::surface_light().into()), ..Default::default() };
    let strong = SegStyle { color: Some(theme::zinc_100().into()), weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    push_subset(text, &SegStyle::default(), &code, &strong, &mut b);
    b.finish()
}

fn tag(label: &str, fg: Rgba, bg: Rgba, border: Rgba) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(px(9.5))
        .font_weight(FontWeight::BOLD)
        .text_color(fg)
        .line_height(relative(1.2))
        .child(label.to_uppercase())
}

fn send(ctx: &MdCtx, text: String, window: &mut Window, cx: &mut App) {
    if let Some(a) = &ctx.actions {
        (a.send)(text, window, cx);
    }
}

fn slide(i: usize, s: &ExplainStep, answer: Option<&String>, pending: bool, block_id: &str, cur: usize, ctx: &MdCtx, ids: &Ids) -> Div {
    let mut col = div().w_full().flex().flex_col();
    if s.is_decision() {
        col = col.child(div().flex().mb(px(8.)).child(tag("decision", ask(), ask_dim(), rgba(0x7aa2f74d))));
    }
    col = col.child(
        div()
            .mb(px(8.))
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(relative(1.38))
            .text_color(theme::zinc_100())
            .child(RichText::new(ids.next(), prose(&s.title)).order(ids.order())),
    );
    let n = s.body.len();
    for (j, line) in s.body.iter().enumerate() {
        col = col.child(if line.is_empty() {
            div().h(px(5.6))
        } else {
            div()
                .when(j + 1 < n, |d| d.mb(px(9.6)))
                .text_size(px(13.))
                .line_height(relative(1.6))
                .text_color(theme::zinc_400())
                .child(RichText::new(ids.next(), prose(line)).order(ids.order()))
        });
    }
    if !s.code.is_empty() {
        let mut art = div()
            .mt(px(10.4))
            .pl(px(12.))
            .border_l_1()
            .border_color(theme::border_light())
            .font_family(theme::FONT_MONO)
            .text_size(px(11.5))
            .line_height(relative(1.6))
            .flex()
            .flex_col();
        for line in &s.code {
            let (bg, fg) = match (line.chars().next(), theme::is_light()) {
                (Some('+'), false) => (Some(rgba(0x2ea04321)), rgb(0xc8e6c9)),
                (Some('+'), true) => (Some(rgba(0x1a7f371a)), rgb(0x0f5323)),
                (Some('-'), false) => (Some(rgba(0xf851491c)), rgb(0xe6c8c8)),
                (Some('-'), true) => (Some(rgba(0xcf222e17)), rgb(0x82151d)),
                _ => (None, theme::zinc_600()),
            };
            art = art.child(
                div()
                    .px(px(6.4))
                    .rounded(px(2.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(fg)
                    .when_some(bg, |d, bg| d.bg(bg))
                    .child(if line.is_empty() { " ".to_owned() } else { line.clone() }),
            );
        }
        col = col.child(art);
    }
    if s.is_decision() {
        match answer {
            Some(label) => {
                col = col.child(
                    div()
                        .mt(px(12.))
                        .px(px(11.2))
                        .py(px(8.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgba(0x7aa2f759))
                        .bg(ask_dim())
                        .flex()
                        .items_center()
                        .gap(px(8.8))
                        .child(div().text_size(px(12.)).text_color(ask()).child("✓"))
                        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_200()).child(label.clone())),
                );
                if pending {
                    col = col.child(
                        div()
                            .mt(px(7.2))
                            .pl(px(1.6))
                            .text_size(px(12.))
                            .text_color(ask())
                            .child("writing the next step…")
                            .with_animation(
                                ElementId::Name(format!("ex-writing-{block_id}").into()),
                                Animation::new(Duration::from_millis(1300)).repeat().with_easing(pulsating_between(0.45, 1.)),
                                |d, t| d.opacity(t),
                            ),
                    );
                }
            }
            None => {
                let mut opts = div().mt(px(12.)).flex().flex_col().gap(px(5.6));
                for (k, o) in s.options.iter().enumerate() {
                    let msg = answer_message(block_id, cur, &o.label);
                    let ctx2 = ctx.clone();
                    let group: SharedString = format!("ex-opt-{block_id}-{i}-{k}").into();
                    opts = opts.child(
                        div()
                            .id(ids.next())
                            .group(group.clone())
                            .w_full()
                            .flex()
                            .items_start()
                            .gap(px(9.6))
                            .px(px(11.2))
                            .py(px(8.))
                            .rounded(px(9.))
                            .border_1()
                            .border_color(theme::border())
                            .cursor_pointer()
                            .hover(|st| st.border_color(rgba(0x7aa2f780)).bg(ask_dim()))
                            .on_click(move |_, window, cx| send(&ctx2, msg.clone(), window, cx))
                            .child(
                                div()
                                    .flex_none()
                                    .mt(px(1.6))
                                    .size(px(18.))
                                    .rounded(px(5.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(10.))
                                    .bg(theme::surface_lighter())
                                    .text_color(theme::zinc_600())
                                    .group_hover(group, |st| st.bg(ask()).text_color(rgb(0x0b1220)))
                                    .child((k + 1).to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .line_height(relative(1.35))
                                            .text_color(theme::zinc_200())
                                            .child(o.label.clone()),
                                    )
                                    .when_some(o.description.clone(), |d, desc| {
                                        d.child(div().mt(px(1.6)).text_size(px(12.)).text_color(theme::zinc_600()).child(desc))
                                    }),
                            ),
                    );
                }
                col = col.child(opts);
            }
        }
    }
    col
}

fn button(id: ElementId, label: &str, disabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(12.8))
        .py(px(6.4))
        .rounded(px(8.))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .when(disabled, |d| d.opacity(0.28))
        .when(!disabled, |d| d.cursor_pointer())
        .child(label.to_owned())
}

pub fn render(source: &str, block_id: &str, ctx: &MdCtx, ids: &Ids) -> AnyElement {
    let parts = ctx.explain.continuations.get(block_id);
    let mut key: Vec<&str> = vec![source];
    key.extend(parts.into_iter().flatten().map(String::as_str));
    let block = super::memo::memo_key("explain", super::memo::hash(&key), || {
        let base = parse_explain(source);
        match parts {
            Some(parts) if base.error.is_none() && !parts.is_empty() => merge_explain(&base, &parts.iter().map(|p| parse_explain(p)).collect::<Vec<_>>()),
            _ => base,
        }
    });
    let block: &ExplainBlock = &block;
    let empty = Default::default();
    let answers = ctx.explain.answers.get(block_id).unwrap_or(&empty);
    let steps = &block.steps;
    if block.error.is_some() || steps.is_empty() {
        return div()
            .my(px(8.))
            .w_full()
            .px(px(12.))
            .py(px(8.))
            .font_family(theme::FONT_MONO)
            .text_size(px(11.))
            .line_height(relative(1.5))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .rounded(px(4.))
            .text_color(theme::zinc_400())
            .child(source.to_owned())
            .into_any_element();
    }

    let cur_key = format!("explain:{block_id}:cur");
    let count_key = format!("explain:{block_id}:count");
    let ask_key = format!("explain:{block_id}:asking");
    let mut cur: usize = state::get(&cur_key);
    // A continuation landed: walk to the first step it brought.
    let prev: Option<usize> = state::get(&count_key);
    if let Some(p) = prev.filter(|p| steps.len() > *p) {
        cur = p;
        state::set(&cur_key, cur);
    }
    state::set(&count_key, Some(steps.len()));
    let cur = cur.min(steps.len() - 1);
    let asking: bool = state::get(&ask_key);
    let step = &steps[cur];
    let waiting = step.is_decision() && !answers.contains_key(&cur);
    let last = cur + 1 == steps.len();
    let open_ended = steps.iter().enumerate().any(|(i, s)| s.is_decision() && !answers.contains_key(&i));

    let mut fig = div().relative().w_full().min_w_0().my(px(14.4)).pl(px(14.4)).flex().flex_col();
    fig = fig.child(div().absolute().left(px(0.)).top(px(4.8)).bottom(px(4.8)).w(px(1.)).bg(hairline()));

    if !block.goal.is_empty() {
        fig = fig.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.8))
                .mb(px(11.2))
                .child(div().mt(px(2.9)).child(tag("goal", acc(), acc_dim(), rgba(0xc8956b47))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.4))
                        .text_color(theme::zinc_100())
                        .child(RichText::new(ids.next(), prose(&block.goal)).order(ids.order())),
                ),
        );
    }

    // The rail: one row whatever the step count.
    let mut rail = div().flex().items_center().pb(px(9.6)).mb(px(13.6)).border_b_1().border_color(theme::border());
    for (i, s) in steps.iter().enumerate() {
        let decision = s.is_decision();
        let (bg, ring) = if i == cur {
            (if decision { ask() } else { acc() }, false)
        } else if i < cur {
            (if decision { ask() } else { done() }, false)
        } else {
            (theme::surface_lighter(), decision)
        };
        let key = cur_key.clone();
        rail = rail.child(
            div()
                .id(ids.next())
                .flex_1()
                .h(px(20.))
                .px(px(1.5))
                .pt(px(8.))
                .cursor_pointer()
                .on_click(move |_, window, _| {
                    state::set(&key, i);
                    window.refresh();
                })
                .child(div().h(px(3.)).rounded(px(2.)).bg(bg).when(ring, |d| d.border_1().border_color(rgba(0x7aa2f78c)))),
        );
    }
    if open_ended {
        let mut dashes = div().flex_1().h(px(20.)).px(px(1.5)).pt(px(9.)).flex().gap(px(3.)).overflow_hidden();
        for _ in 0..12 {
            dashes = dashes.child(div().flex_none().w(px(6.)).h(px(2.)).bg(theme::surface_lighter()));
        }
        rail = rail.child(dashes);
    }
    rail = rail.child(
        div()
            .flex_none()
            .pl(px(11.2))
            .text_size(px(11.))
            .text_color(theme::zinc_600())
            .child(format!("{} / {}{}", cur + 1, steps.len(), if open_ended { "+" } else { "" })),
    );
    fig = fig.child(rail);

    // The frame holds the tallest explanation step: all of them sit in the
    // same grid cell, only the current one visible. Decisions are left out of
    // the floor, as on the web.
    let mut frame = div().relative().w_full().grid().grid_cols(1);
    for (i, s) in steps.iter().enumerate() {
        if i != cur && s.is_decision() {
            continue;
        }
        let pending = answers.contains_key(&i) && i + 1 == steps.len();
        frame = frame.child(
            slide(i, s, answers.get(&i), pending, block_id, cur, ctx, ids)
                .col_start(1)
                .row_start(1)
                .when(i != cur, |d| d.invisible()),
        );
    }
    if asking {
        let mut over = div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .right(px(0.))
            .min_h_full()
            .flex()
            .flex_col()
            .gap(px(1.6))
            .p(px(7.2))
            .rounded(px(8.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .when(!theme::is_light(), |d| d.shadow_lg())
            .child(
                div()
                    .mb(px(6.4))
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(acc())
                    .child("SEND IT BACK TO THE AGENT"),
            );
        let extra: Vec<(String, String)> = step.asks.iter().map(|a| (a.clone(), a.clone())).collect();
        let modes = REWRITE_MODES.iter().map(|(l, a)| (l.to_string(), a.to_string())).chain(extra);
        for (label, ask_text) in modes {
            let msg = rewrite_message(block_id, cur, &ask_text);
            let (ctx2, key) = (ctx.clone(), ask_key.clone());
            over = over.child(
                div()
                    .id(ids.next())
                    .px(px(9.6))
                    .py(px(7.2))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .text_size(px(13.))
                    .text_color(theme::zinc_400())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::surface_lighter()).border_color(theme::border()).text_color(theme::zinc_200()))
                    .on_click(move |_, window, cx| {
                        state::set(&key, false);
                        send(&ctx2, msg.clone(), window, cx);
                        window.refresh();
                    })
                    .child(label),
            );
        }
        frame = frame.child(over);
    }
    fig = fig.child(frame);

    let next_disabled = waiting || last;
    let (k_next, k_back, k_ask) = (cur_key.clone(), cur_key.clone(), ask_key.clone());
    let n = steps.len();
    let mut acts = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .mt(px(14.4))
        .pt(px(12.))
        .border_t_1()
        .border_color(theme::border())
        .child(
            button(ids.next(), if last && !open_ended { "Done ✓" } else { "Got it, next →" }, next_disabled)
                .bg(acc())
                .text_color(rgb(0x1a1207))
                .when(!next_disabled, |d| {
                    d.hover(|s| s.bg(rgb(0xd6a47c))).on_click(move |_, window, _| {
                        state::set(&k_next, (cur + 1).min(n - 1));
                        window.refresh();
                    })
                }),
        )
        .child(
            button(ids.next(), "← Back", cur == 0)
                .border_1()
                .border_color(theme::border())
                .text_color(theme::zinc_600())
                .when(cur > 0, |d| {
                    d.hover(|s| s.text_color(theme::zinc_200()).border_color(theme::border_light())).on_click(move |_, window, _| {
                        state::set(&k_back, cur - 1);
                        window.refresh();
                    })
                }),
        );
    acts = if waiting {
        acts.child(div().ml_auto().text_size(px(11.5)).text_color(theme::zinc_600()).child("pick one to continue"))
    } else {
        acts.child(
            button(ids.next(), "I didn't get this", false)
                .ml_auto()
                .text_color(theme::zinc_600())
                .hover(|s| s.text_color(acc()))
                .on_click(move |_, window, _| {
                    let a: bool = state::get(&k_ask);
                    state::set(&k_ask, !a);
                    window.refresh();
                }),
        )
    };
    fig.child(acts).into_any_element()
}

pub fn pending() -> AnyElement {
    div()
        .relative()
        .w_full()
        .my(px(14.4))
        .pl(px(14.4))
        .child(div().absolute().left(px(0.)).top(px(4.8)).bottom(px(4.8)).w(px(1.)).bg(hairline()))
        .child(super::diff_doc_view::pending_bars("ex-pending", [0.52, 0.78, 0.64]))
        .into_any_element()
}
