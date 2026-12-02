//! A ```ui block (`components/UiBlock.tsx`): components drawn by the app, not
//! the agent. No frame or header; each piece reads as part of the message.

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::inline::{mono, push_subset};
use super::text::{RichText, RunBuilder, Runs, SegStyle};
use super::ui_block::{CalloutTone, Tone, Trend, UiNode, choice_message, parse_ui_block};
use super::{Ids, MdCtx, blocks, colors, state};
use crate::theme;

/// `inline()`: code in violet on the raised surface, strong in zinc-200.
fn inline(text: &str) -> Runs {
    let mut b = RunBuilder::default();
    let code = SegStyle { font: Some(mono()), color: Some(colors::violet_300().into()), pill: Some(theme::surface_lighter().into()), ..Default::default() };
    let strong = SegStyle { color: Some(theme::zinc_200().into()), weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    push_subset(text, &SegStyle::default(), &code, &strong, &mut b);
    b.finish()
}

fn rich(ids: &Ids, runs: Runs) -> RichText {
    RichText::new(ids.next(), runs).order(ids.order())
}

fn tone_bg(t: Tone) -> Rgba {
    match t {
        Tone::Accent => colors::violet_400(),
        Tone::Red => theme::red_400(),
        Tone::Amber => theme::amber_400(),
        Tone::Green => theme::green_400(),
        Tone::Blue => theme::blue_400_v4(),
        Tone::Muted => theme::zinc_500(),
    }
}

fn label(text: &str) -> Option<Div> {
    (!text.is_empty()).then(|| {
        div().mb(px(8.)).text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child(text.to_uppercase())
    })
}

fn callout(tone: CalloutTone, text: &str, ids: &Ids) -> Div {
    let (c, glyph) = match tone {
        CalloutTone::Warn => (theme::amber_400(), "!"),
        CalloutTone::Info => (theme::blue_400_v4(), "i"),
        CalloutTone::Ok => (theme::green_400(), "✓"),
    };
    div()
        .w_full()
        .flex()
        .gap(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .border_l(px(3.))
        .border_color(c)
        .bg(theme::alpha(c, 0.1))
        .child(div().flex_none().font_weight(FontWeight::BOLD).text_color(c).child(glyph))
        .child(div().flex_1().min_w_0().child(rich(ids, inline(text))))
}

fn flow(key: &str, lbl: &str, steps: &[super::ui_block::FlowStep], ids: &Ids) -> Div {
    let k = format!("{key}:flow");
    let initial = steps.iter().position(|s| s.hot).unwrap_or(0);
    let cur = state::get::<Option<usize>>(&k).unwrap_or(initial).min(steps.len() - 1);
    let mut row = div().w_full().flex().items_stretch();
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            row = row.child(div().flex_none().flex().items_center().justify_center().px(px(6.)).text_color(theme::zinc_600()).child("→"));
        }
        let on = i == cur;
        let kk = k.clone();
        row = row.child(
            div()
                .id(ids.next())
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .cursor_pointer()
                .map(|d| {
                    if on {
                        d.border_color(colors::violet_400()).bg(theme::alpha(colors::violet_400(), 0.1))
                    } else {
                        d.border_color(theme::border()).bg(theme::surface()).hover(|s| s.border_color(theme::border_light()))
                    }
                })
                .on_click(move |_, window, _| {
                    state::set(&kk, Some(i));
                    window.refresh();
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::zinc_200())
                        .when(s.hot, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(theme::red_400())))
                        .child(div().min_w_0().truncate().child(s.title.clone())),
                )
                .when(!s.sub.is_empty(), |d| {
                    d.child(div().truncate().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(s.sub.clone()))
                }),
        );
    }
    let mut col = div().w_full().flex().flex_col().children(label(lbl)).child(row);
    if let Some(step) = steps.get(cur).filter(|s| !s.text.is_empty()) {
        col = col.child(div().mt(px(8.)).px(px(2.)).min_h(px(31.)).text_color(theme::zinc_400()).child(rich(ids, inline(&step.text))));
    }
    col
}

fn fmt_num(n: f64) -> String {
    if n.fract() == 0. && n.abs() < 1e15 { format!("{}", n as i64) } else { format!("{n}") }
}

fn bars(key: &str, lbl: &str, views: &[String], unit: &str, bars: &[super::ui_block::Bar], ids: &Ids) -> Div {
    let k = format!("{key}:view");
    let view: usize = state::get(&k);
    let max = bars.iter().flat_map(|b| b.values.iter().copied()).fold(1f64, f64::max);
    let scale = if unit == "%" { max.max(100.) } else { max };
    let mut col = div().w_full().flex().flex_col().children(label(lbl));
    if views.len() > 1 {
        let mut seg = div().flex().p(px(2.)).mb(px(12.)).bg(theme::surface()).border_1().border_color(theme::border()).rounded(px(8.));
        for (i, v) in views.iter().enumerate() {
            let kk = k.clone();
            seg = seg.child(
                div()
                    .id(ids.next())
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .map(|d| {
                        if i == view {
                            d.bg(theme::surface_lighter()).text_color(theme::zinc_200())
                        } else {
                            d.text_color(theme::zinc_400()).hover(|s| s.text_color(theme::zinc_300()))
                        }
                    })
                    .on_click(move |_, window, _| {
                        state::set(&kk, i);
                        window.refresh();
                    })
                    .child(v.clone()),
            );
        }
        col = col.child(div().flex().child(seg));
    }
    // `grid-cols-[minmax(80px,max-content)_1fr_auto]`: the label column is as
    // wide as the longest label, at least 80px.
    let label_w = bars.iter().map(|b| b.label.chars().count()).max().unwrap_or(0) as f32 * 7.2;
    let value_w = bars.iter().map(|b| (fmt_num(b.values[view.min(b.values.len() - 1)]) + unit).chars().count()).max().unwrap_or(0) as f32 * 7.;
    let mut grid = div().w_full().flex().flex_col().gap(px(8.));
    for b in bars {
        let v = b.values.get(view).copied().unwrap_or(0.);
        let frac = if scale > 0. { (v / scale).clamp(0., 1.) as f32 } else { 0. };
        grid = grid.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_none().w(px(label_w.max(80.))).truncate().text_color(theme::zinc_400()).child(b.label.clone()))
                .child(
                    div()
                        .flex_1()
                        .h(px(8.))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .bg(theme::surface_lighter())
                        .child(div().h_full().w(relative(frac)).rounded(px(4.)).bg(tone_bg(b.tone))),
                )
                .child(
                    div()
                        .flex_none()
                        .min_w(px(value_w))
                        .flex()
                        .justify_end()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.))
                        .text_color(theme::zinc_400())
                        .child(format!("{}{unit}", fmt_num(v))),
                ),
        );
    }
    col.child(grid)
}

fn stats(lbl: &str, stats: &[super::ui_block::Stat]) -> Div {
    let mut wrap = div().w_full().flex().flex_wrap().gap(px(10.));
    for s in stats {
        let mut card = div()
            .min_w(px(130.))
            .px(px(12.))
            .py(px(8.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .rounded(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(s.value.clone()))
                    .when(!s.delta.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(match s.trend {
                                    Trend::Good => theme::green_400(),
                                    Trend::Bad => theme::red_400(),
                                    Trend::None => theme::zinc_400(),
                                })
                                .child(s.delta.clone()),
                        )
                    }),
            )
            .child(div().text_size(px(11.)).text_color(theme::zinc_500()).child(s.label.clone()));
        card.style().flex_grow = Some(1.);
        card.style().flex_basis = Some(px(130.).into());
        wrap = wrap.child(card);
    }
    div().w_full().flex().flex_col().children(label(lbl)).child(wrap)
}

fn files(lbl: &str, files: &[super::ui_block::FileItem], ctx: &MdCtx, ids: &Ids) -> Div {
    let mut list = div().w_full().py(px(6.)).bg(theme::surface()).border_1().border_color(theme::border()).rounded(px(8.)).flex().flex_col();
    for f in files {
        let (fg, bg) = match f.status.as_str() {
            "M" => (theme::amber_400(), theme::alpha(theme::amber_400(), 0.1)),
            "A" => (theme::green_400(), theme::alpha(theme::green_400(), 0.1)),
            "D" => (theme::red_400(), theme::alpha(theme::red_400(), 0.1)),
            _ => (theme::zinc_400(), theme::surface_lighter()),
        };
        let (actions, path) = (ctx.actions.clone(), f.path.clone());
        list = list.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(2.))
                .child(
                    div()
                        .id(ids.next())
                        .flex_none()
                        .max_w(relative(0.6))
                        .truncate()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.5))
                        .text_color(theme::zinc_300())
                        .cursor_pointer()
                        .hover(|s| s.text_color(colors::violet_300()))
                        .on_click(move |_, window, cx| {
                            if let Some(a) = &actions {
                                (a.open_file)(path.clone(), None, window, cx);
                            }
                        })
                        .child(f.path.clone()),
                )
                .child(div().flex_1().min_w_0().truncate().text_color(theme::zinc_500()).child(f.note.clone()))
                .when(!f.status.is_empty(), |d| {
                    d.child(div().flex_none().px(px(6.)).rounded(px(4.)).font_family(theme::FONT_MONO).text_size(px(10.)).text_color(fg).bg(bg).child(f.status.clone()))
                }),
        );
    }
    div().w_full().flex().flex_col().children(label(lbl)).child(list)
}

fn choice(key: &str, lbl: &str, choices: &[super::ui_block::Choice], ctx: &MdCtx, ids: &Ids) -> Div {
    let sent_key = format!("codiby-ui-choice:{key}");
    let pick_key = format!("{sent_key}:picked");
    let sent: Option<String> = state::get(&sent_key);
    let picked: Option<String> = state::get::<Option<String>>(&pick_key).or_else(|| sent.clone());
    let mut grid = div().w_full().flex().flex_wrap().gap(px(10.));
    for c in choices {
        let on = picked.as_deref() == Some(c.title.as_str());
        let (pk, title) = (pick_key.clone(), c.title.clone());
        let mut card = div()
            .id(ids.next())
            .min_w(px(170.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .bg(theme::surface())
            .map(|d| {
                if on {
                    d.border_color(colors::violet_400()).shadow(vec![BoxShadow {
                        color: theme::alpha(colors::violet_400(), 0.15).into(),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(3.),
                        inset: false,
                    }])
                } else {
                    d.border_color(theme::border_light())
                }
            })
            .when(sent.is_some() && !on, |d| d.opacity(0.4))
            .when(sent.is_none(), |d| {
                d.cursor_pointer().when(!on, |d| d.hover(|s| s.border_color(theme::alpha(colors::violet_400(), 0.6)))).on_click(move |_, window, _| {
                    state::set(&pk, Some(title.clone()));
                    window.refresh();
                })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::zinc_200())
                    .child(c.title.clone())
                    .when(c.recommended, |d| {
                        d.child(
                            div()
                                .px(px(6.))
                                .rounded(px(4.))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::green_400())
                                .bg(theme::alpha(theme::green_400(), 0.1))
                                .child("Recommended"),
                        )
                    }),
            )
            .when(!c.text.is_empty(), |d| d.child(div().mt(px(4.)).text_size(px(11.5)).text_color(theme::zinc_400()).child(rich(ids, inline(&c.text)))));
        card.style().flex_grow = Some(1.);
        card.style().flex_basis = Some(px(170.).into());
        grid = grid.child(card);
    }
    let enabled = picked.is_some() && sent.is_none();
    let text = match (&sent, &picked) {
        (Some(_), _) => "Sent".to_owned(),
        (None, Some(p)) => format!("Send: {p}"),
        _ => "Send".to_owned(),
    };
    let (ctx2, lbl2) = (ctx.clone(), lbl.to_owned());
    let button = div()
        .id(ids.next())
        .px(px(14.))
        .py(px(6.))
        .rounded(px(6.))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(colors::violet_400())
        .text_color(colors::zinc_950())
        .when(!enabled, |d| d.opacity(0.3))
        .when(enabled, |d| {
            d.cursor_pointer().on_click(move |_, window, cx| {
                let Some(p) = state::get::<Option<String>>(&pick_key) else { return };
                state::set(&sent_key, Some(p.clone()));
                if let Some(a) = &ctx2.actions {
                    (a.send)(choice_message(&lbl2, &p), window, cx);
                }
                window.refresh();
            })
        })
        .child(text);
    div().w_full().flex().flex_col().children(label(lbl)).child(grid).child(div().mt(px(10.)).flex().justify_end().child(button))
}

pub fn render(source: &str, block_id: &str, ctx: &MdCtx, ids: &Ids, window: &mut Window, cx: &mut App) -> AnyElement {
    let nodes = super::memo::memo("ui", source, parse_ui_block);
    if nodes.is_empty() {
        return div().text_size(px(11.)).text_color(theme::zinc_500()).child(source.to_owned()).into_any_element();
    }
    let mut col = div().w_full().min_w_0().my(px(4.)).flex().flex_col().gap(px(16.));
    for (i, node) in nodes.iter().enumerate() {
        let key = format!("{block_id}:{i}");
        col = col.child(match node {
            UiNode::Md(t) => blocks::render_doc(t, ctx, ids, window, cx),
            UiNode::Callout { tone, text } => callout(*tone, text, ids).into_any_element(),
            UiNode::Flow { label, steps } => flow(&key, label, steps, ids).into_any_element(),
            UiNode::Bars { label, views, unit, bars: b } => bars(&key, label, views, unit, b, ids).into_any_element(),
            UiNode::Stats { label, stats: s } => stats(label, s).into_any_element(),
            UiNode::Files { label, files: f } => files(label, f, ctx, ids).into_any_element(),
            UiNode::Choice { label, choices } => choice(&key, label, choices, ctx, ids).into_any_element(),
            UiNode::Html(html) => html_block(&key, html, window, cx),
        });
    }
    col.into_any_element()
}

#[cfg(target_os = "macos")]
fn html_block(key: &str, html: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    super::html_frame::render(key, html, window, cx)
}

#[cfg(not(target_os = "macos"))]
fn html_block(_key: &str, html: &str, _window: &mut Window, cx: &mut App) -> AnyElement {
    fallback(html, cx)
}

/// Where no web view can be hosted: say what the block is and offer it in
/// the browser.
pub fn fallback(html: &str, _cx: &mut App) -> AnyElement {
    let doc = super::html_frame_doc(html);
    div()
        .id(ElementId::Name(format!("cx-html-{}", doc.len()).into()))
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().flex_1().text_size(px(12.)).text_color(theme::zinc_400()).child("Interactive visual (HTML)"))
        .child(
            div()
                .id("cx-html-open")
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border_light())
                .text_size(px(11.5))
                .text_color(theme::zinc_300())
                .cursor_pointer()
                .hover(|s| s.bg(theme::surface_light()))
                .on_click(move |_, _, cx| {
                    let path = std::env::temp_dir().join(format!("codiby-cx-html-{}.html", std::process::id()));
                    if std::fs::write(&path, &doc).is_ok() {
                        cx.open_url(&format!("file://{}", path.display()));
                    }
                })
                .child("Open in browser"),
        )
        .into_any_element()
}

pub fn pending() -> AnyElement {
    let pulse = |id: &'static str, d: Div| {
        d.with_animation(id, Animation::new(Duration::from_millis(2000)).repeat().with_easing(pulsating_between(0.5, 1.)), |d, t| d.opacity(t))
    };
    div()
        .w_full()
        .my(px(4.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(pulse("ui-pending-a", div().h(px(12.)).w(relative(0.4)).rounded(px(4.)).bg(theme::surface_lighter())))
        .child(pulse("ui-pending-b", div().h(px(64.)).w_full().rounded(px(8.)).bg(theme::surface_light())))
        .into_any_element()
}
