//! Skills modal (`SkillsModal.tsx`): user skills plus the active session's
//! project skills (`/skills`), a searchable list with scope filters, and an
//! editor for name, content, description and allowed tools.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::{chip, close_button, eyebrow, modal_frame, modal_header, qs, search_box, tag, tag_colors, tokens};
use crate::api;
use crate::app::CodibyApp;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Filter {
    #[default]
    All,
    User,
    Project,
}

impl Filter {
    fn id(self) -> &'static str {
        match self {
            Filter::All => "all",
            Filter::User => "user",
            Filter::Project => "project",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Skill {
    pub id: String,
    pub name: String,
    pub source: String,
    pub scope: String,
    pub description: String,
    pub path: String,
}

impl Skill {
    fn parse(v: &Value) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        Some(Skill {
            id: v.get("id")?.as_str()?.to_owned(),
            name: s("name"),
            source: s("source"),
            scope: s("scope"),
            description: s("description"),
            path: s("path"),
        })
    }
}

/// The skill open in the editor. Name, description and body live in the inputs.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    pub is_new: bool,
    pub id: Option<String>,
    pub source: String,
    pub scope: String,
    pub path: Option<String>,
    pub allowed_tools: Vec<String>,
}

pub(crate) struct Inputs {
    pub search: Entity<InputState>,
    pub name: Entity<InputState>,
    pub description: Entity<TextareaState>,
    pub body: Entity<TextareaState>,
    pub tool: Entity<InputState>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
pub(crate) struct SkillsState {
    pub skills: Vec<Skill>,
    pub loading: bool,
    pub filter: Filter,
    pub project_root: Option<String>,
    pub draft: Option<Draft>,
    /// `snapshot()` of the draft as last loaded or saved.
    pub baseline: String,
    pub saving: bool,
    pub error: Option<String>,
    pub adding_tool: bool,
    /// Skill id whose delete button was pressed once.
    pub confirm_delete: Option<String>,
    /// Escape was pressed with unsaved edits; the next one discards them.
    pub confirm_discard: bool,
    pub inputs: Option<Inputs>,
}

/// The fields that count as "changed" for dirty tracking.
pub(crate) fn snapshot(name: &str, description: &str, tools: &[String], body: &str) -> String {
    json!({"name": name, "description": description, "allowedTools": tools, "body": body}).to_string()
}

/// List order and filtering of `shown` in `SkillsModal.tsx`.
pub(crate) fn shown<'a>(skills: &'a [Skill], filter: Filter, query: &str) -> Vec<&'a Skill> {
    let q = query.trim().to_lowercase();
    let mut v: Vec<&Skill> = skills
        .iter()
        .filter(|s| filter == Filter::All || s.scope == filter.id())
        .filter(|s| q.is_empty() || s.name.to_lowercase().contains(&q) || s.description.to_lowercase().contains(&q))
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.source.cmp(&b.source)));
    v
}

impl CodibyApp {
    pub(crate) fn skills_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.active_session().map(|s| s.cwd.clone()).filter(|c| !c.is_empty());
        let st = &mut self.overlays.skills;
        st.draft = None;
        st.error = None;
        st.confirm_delete = None;
        st.confirm_discard = false;
        st.adding_tool = false;
        st.project_root = root;
        if st.project_root.is_none() && st.filter == Filter::Project {
            st.filter = Filter::All;
        }
        if self.overlays.skills.inputs.is_none() {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search skills…"));
            let name = cx.new(|cx| InputState::new(window, cx).placeholder("skill-name"));
            let description = cx.new(|cx| TextareaState::new(window, cx).placeholder("What this skill does and when to use it."));
            let body = cx.new(|cx| TextareaState::new(window, cx));
            let tool = cx.new(|cx| InputState::new(window, cx).placeholder("Bash"));
            let notify = |this: &mut Self, ev: &InputEvent, cx: &mut Context<Self>| {
                if matches!(ev, InputEvent::Change) {
                    this.overlays.skills.confirm_discard = false;
                    cx.notify();
                }
            };
            let subs = vec![
                cx.subscribe_in(&search, window, move |this, _, ev, _, cx| notify(this, ev, cx)),
                cx.subscribe_in(&name, window, move |this, _, ev, _, cx| notify(this, ev, cx)),
                cx.subscribe_in(&description, window, move |this, _, ev, _, cx| notify(this, ev, cx)),
                cx.subscribe_in(&body, window, move |this, _, ev, _, cx| notify(this, ev, cx)),
                cx.subscribe_in(&tool, window, |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => this.skills_commit_tool(window, cx),
                    _ => {}
                }),
            ];
            self.overlays.skills.inputs = Some(Inputs { search, name, description, body, tool, _subs: subs });
        }
        if let Some(i) = &self.overlays.skills.inputs {
            i.search.update(cx, |s, cx| s.focus(window, cx));
        }
        self.skills_load(cx);
    }

    fn skills_load(&mut self, cx: &mut Context<Self>) {
        self.overlays.skills.loading = true;
        let root = self.overlays.skills.project_root.clone();
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::new();
                    let mut paths = vec!["/skills?scope=user".to_string()];
                    if let Some(r) = root {
                        paths.push(format!("/skills?scope=project&root={}", qs(&r)));
                    }
                    for p in paths {
                        match api::get_json(port, &p) {
                            Ok(Value::Array(a)) => out.extend(a.iter().filter_map(Skill::parse)),
                            Ok(_) => {}
                            Err(e) => eprintln!("codiby: skills: {e}"),
                        }
                    }
                    out
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.overlays.skills.skills = list;
                this.overlays.skills.loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Current editor values: (name, description, body).
    fn skills_fields(&self, cx: &App) -> Option<(String, String, String)> {
        let i = self.overlays.skills.inputs.as_ref()?;
        Some((i.name.read(cx).value().to_string(), i.description.read(cx).value().to_string(), i.body.read(cx).value().to_string()))
    }

    pub(crate) fn skills_dirty(&self, cx: &App) -> bool {
        let st = &self.overlays.skills;
        let (Some(d), Some((name, desc, body))) = (&st.draft, self.skills_fields(cx)) else { return false };
        if d.is_new { !name.trim().is_empty() } else { snapshot(&name, &desc, &d.allowed_tools, &body) != st.baseline }
    }

    pub(crate) fn skills_can_close(&mut self, cx: &mut Context<Self>) -> bool {
        let st = &mut self.overlays.skills;
        if st.adding_tool {
            st.adding_tool = false;
            return false;
        }
        if self.skills_dirty(cx) && !self.overlays.skills.confirm_discard {
            self.overlays.skills.confirm_discard = true;
            return false;
        }
        true
    }

    fn skills_fill(&mut self, name: &str, desc: &str, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = &self.overlays.skills.inputs else { return };
        let (n, d, b) = (name.to_owned(), desc.to_owned(), body.to_owned());
        i.name.update(cx, |s, cx| s.set_value(n, window, cx));
        i.description.update(cx, |s, cx| s.set_value(d, window, cx));
        i.body.update(cx, |s, cx| s.set_value(b, window, cx));
    }

    fn skills_select(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.skills.error = None;
        self.overlays.skills.confirm_discard = false;
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let path = format!("/skills/{}", qs(&id));
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(full) if full.get("id").is_some() => {
                        let s = |k: &str| full.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                        let tools: Vec<String> = full["allowedTools"]
                            .as_array()
                            .map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
                            .unwrap_or_default();
                        let (name, desc, body) = (s("name"), s("description"), s("body"));
                        this.overlays.skills.baseline = snapshot(&name, &desc, &tools, &body);
                        this.overlays.skills.draft = Some(Draft {
                            is_new: false,
                            id: Some(s("id")),
                            source: s("source"),
                            scope: s("scope"),
                            path: Some(s("path")).filter(|p| !p.is_empty()),
                            allowed_tools: tools,
                        });
                        this.skills_fill(&name, &desc, &body, window, cx);
                    }
                    _ => this.overlays.skills.error = Some("Could not load skill.".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn skills_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = &mut self.overlays.skills;
        let scope = if st.filter == Filter::Project && st.project_root.is_some() { "project" } else { "user" };
        st.error = None;
        st.confirm_discard = false;
        st.baseline.clear();
        st.draft = Some(Draft { is_new: true, id: None, source: "claude".into(), scope: scope.into(), path: None, allowed_tools: Vec::new() });
        self.skills_fill("", "", "# New skill\n\n", window, cx);
        if let Some(i) = &self.overlays.skills.inputs {
            i.name.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn skills_commit_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = &mut self.overlays.skills;
        if !st.adding_tool {
            return;
        }
        let Some(i) = &st.inputs else { return };
        let v = i.tool.read(cx).value().trim().to_string();
        let tool = i.tool.clone();
        if let Some(d) = &mut st.draft {
            if !v.is_empty() && !d.allowed_tools.contains(&v) {
                d.allowed_tools.push(v);
            }
        }
        st.adding_tool = false;
        tool.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn skills_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.skills_dirty(cx) || self.overlays.skills.saving {
            return;
        }
        let Some((name, desc, body)) = self.skills_fields(cx) else { return };
        let Some(d) = self.overlays.skills.draft.clone() else { return };
        let root = self.overlays.skills.project_root.clone();
        if d.is_new && d.scope == "project" && root.is_none() {
            self.overlays.skills.error = Some("No project root for the active session.".into());
            return;
        }
        self.overlays.skills.saving = true;
        self.overlays.skills.error = None;
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let d2 = d.clone();
            let (n2, de2, b2) = (name.clone(), desc.clone(), body.clone());
            let res = cx
                .background_executor()
                .spawn(async move {
                    if d2.is_new {
                        let mut path = format!("/skills?scope={}", d2.scope);
                        if d2.scope == "project" {
                            if let Some(r) = &root {
                                path.push_str(&format!("&root={}", qs(r)));
                            }
                        }
                        let payload = json!({"name": n2.trim(), "description": de2, "body": b2, "source": d2.source, "allowedTools": d2.allowed_tools, "format": "dir"});
                        api::send_json(port, "POST", &path, &payload)
                    } else {
                        let path = format!("/skills/{}/update", qs(d2.id.as_deref().unwrap_or("")));
                        api::send_json(port, "POST", &path, &json!({"name": n2, "description": de2, "body": b2, "allowedTools": d2.allowed_tools}))
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.overlays.skills.saving = false;
                match res {
                    Ok(v) if v.get("error").is_some() => this.overlays.skills.error = v["error"].as_str().map(str::to_owned),
                    Ok(v) => {
                        if d.is_new {
                            if let Some(id) = v.get("id").and_then(Value::as_str) {
                                this.skills_select(id.to_owned(), window, cx);
                            }
                        } else {
                            this.overlays.skills.baseline = snapshot(&name, &desc, &d.allowed_tools, &body);
                        }
                        this.skills_load(cx);
                    }
                    Err(e) => this.overlays.skills.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Two clicks: the first arms the button, the second removes the skill from disk.
    fn skills_delete(&mut self, id: String, cx: &mut Context<Self>) {
        if self.overlays.skills.confirm_delete.as_deref() != Some(id.as_str()) {
            self.overlays.skills.confirm_delete = Some(id);
            cx.notify();
            return;
        }
        self.overlays.skills.confirm_delete = None;
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let path = format!("/skills/{}/delete", qs(&id));
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &json!({})) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = res {
                    this.overlays.skills.error = Some(e.to_string());
                }
                if this.overlays.skills.draft.as_ref().and_then(|d| d.id.as_deref()) == Some(id.as_str()) {
                    this.overlays.skills.draft = None;
                }
                this.skills_load(cx);
            });
        })
        .detach();
    }

    pub(crate) fn render_skills(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.skills_dirty(cx);
        let st = &self.overlays.skills;
        let Some(inputs) = &st.inputs else { return modal_frame() };
        let query = inputs.search.read(cx).value().to_string();
        let list = shown(&st.skills, st.filter, &query);
        let count = format!("{} {}", list.len(), if list.len() == 1 { "skill" } else { "skills" });

        let mut header = modal_header(IconName::Sparkles, "Skills", count);
        match &st.draft {
            Some(d) if d.is_new => {
                header = header.child(div().ml_auto().text_size(px(11.)).font_family(theme::FONT_MONO).text_color(theme::alpha(tokens::violet_300(), 0.8)).child("New skill"))
            }
            Some(d) if d.path.is_some() => {
                header = header.child(
                    div().ml_auto().max_w(relative(0.46)).truncate().text_size(px(11.)).font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child(d.path.clone().unwrap_or_default()),
                )
            }
            _ => header = header.child(div().ml_auto()),
        }
        header = header.child(close_button("skills-close").ml(px(if st.draft.is_some() { 12. } else { 0. })).on_click(cx.listener(|this, _, window, cx| {
            if this.skills_can_close(cx) {
                this.close_modal(window, cx);
            }
            cx.notify();
        })));

        // Left — list.
        let mut filters = div().flex().gap(px(4.));
        for f in [Filter::All, Filter::User, Filter::Project] {
            let disabled = f == Filter::Project && st.project_root.is_none();
            filters = filters.child(
                chip(SharedString::from(format!("skill-filter-{}", f.id())), f.id(), st.filter == f, false)
                    .when(disabled, |d| d.opacity(0.4).cursor_default())
                    .when(!disabled, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.overlays.skills.filter = f;
                            cx.notify();
                        }))
                    }),
            );
        }
        let mut rows = div().id("skills-list").flex_1().min_h_0().overflow_y_scroll().p(px(6.)).flex().flex_col();
        if st.loading {
            rows = rows.child(div().px(px(8.)).py(px(12.)).text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…"));
        } else if list.is_empty() {
            rows = rows.child(div().px(px(8.)).py(px(12.)).text_size(px(12.)).text_color(theme::zinc_600()).child("No skills found."));
        }
        let selected = st.draft.as_ref().and_then(|d| d.id.clone());
        for (i, s) in list.iter().enumerate() {
            let active = selected.as_deref() == Some(s.id.as_str());
            let (fg, bg) = tag_colors(&s.source);
            let id = s.id.clone();
            let del_id = s.id.clone();
            let arming = st.confirm_delete.as_deref() == Some(s.id.as_str());
            rows = rows.child(
                div()
                    .id(("skill-row", i))
                    .group("skill-row")
                    .relative()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .cursor_pointer()
                    .map(|d| if active { d.bg(theme::surface_light()).border_color(theme::border_light()) } else { d.border_color(transparent_black()).hover(|s| s.bg(theme::surface_light())) })
                    .on_click(cx.listener(move |this, _, window, cx| this.skills_select(id.clone(), window, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().min_w_0().truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child(s.name.clone()))
                            .child(tag(&s.source, fg, bg)),
                    )
                    .child(if s.description.is_empty() {
                        div().mt(px(4.)).text_size(px(11.)).italic().text_color(theme::zinc_600()).child("No description")
                    } else {
                        div().mt(px(4.)).text_size(px(11.)).line_height(relative(1.375)).text_color(theme::zinc_500()).line_clamp(2).child(s.description.clone())
                    })
                    .child(
                        div()
                            .id(("skill-del", i))
                            .absolute()
                            .right(px(8.))
                            .top(px(10.))
                            .h(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .map(|d| {
                                if arming {
                                    d.px(px(8.)).bg(theme::alpha(theme::red_400(), 0.15)).text_color(theme::red_300()).text_size(px(11.)).child(Icon::new(IconName::Trash).size(px(14.))).child("Delete?")
                                } else {
                                    d.w(px(26.))
                                        .bg(theme::surface_lighter())
                                        .text_color(theme::zinc_500())
                                        .invisible()
                                        .group_hover("skill-row", |s| s.visible())
                                        .hover(|s| s.text_color(theme::red_400()).bg(theme::alpha(theme::red_400(), 0.12)))
                                        .child(Icon::new(IconName::Trash).size(px(14.)))
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.skills_delete(del_id.clone(), cx);
                            })),
                    ),
            );
        }
        let left = div()
            .w(px(270.))
            .flex_none()
            .border_r_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .child(div().p(px(12.)).border_b_1().border_color(theme::border()).flex().flex_col().gap(px(10.)).child(search_box(&inputs.search)).child(filters))
            .child(rows)
            .child(
                div()
                    .id("skill-new")
                    .m(px(8.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::border_light())
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::zinc_400())
                    .hover(|s| s.text_color(tokens::violet_300()).border_color(tokens::violet_300()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.skills_new(window, cx);
                        cx.notify();
                    }))
                    .child(Icon::new(IconName::Plus).size(px(14.)))
                    .child("New skill"),
            );

        // Right — detail / editor.
        let right = match &st.draft {
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_600())
                .child(st.error.clone().unwrap_or_else(|| "Select a skill to view and edit, or create a new one.".into())),
            Some(d) => self.render_skill_editor(d, inputs, dirty, cx),
        };

        modal_frame().child(header).child(div().flex_1().min_h_0().flex().overflow_hidden().child(left).child(right))
    }

    fn render_skill_editor(&self, d: &Draft, inputs: &Inputs, dirty: bool, cx: &mut Context<Self>) -> Div {
        let st = &self.overlays.skills;
        let field = |el: AnyElement| {
            div().w_full().bg(theme::base()).border_1().border_color(theme::border()).rounded(px(6.)).child(el)
        };
        let content_label = if d.source == "agent" { "skill.md · markdown" } else { "SKILL.md · markdown" };
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div().flex_none().child(eyebrow("Name").mb(px(6.))).child(field(
                    Input::new(&inputs.name).appearance(false).px(px(10.)).py(px(8.)).text_size(px(12.5)).text_color(theme::zinc_200()).into_any_element(),
                )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(eyebrow("Content"))
                            .child(div().text_size(px(10.)).font_family(theme::FONT_MONO).text_color(theme::zinc_700()).child(content_label)),
                    )
                    .child(
                        div().flex_1().min_h_0().bg(theme::base()).border_1().border_color(theme::border()).rounded(px(8.)).px(px(16.)).py(px(14.)).child(
                            Textarea::new(&inputs.body)
                                .appearance(false)
                                .p_0()
                                .h_full()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(12.5))
                                .line_height(relative(1.625))
                                .text_color(theme::zinc_300()),
                        ),
                    ),
            );

        let meta: AnyElement = if d.is_new {
            let mut src = div().flex().flex_wrap().gap(px(4.));
            for s in ["claude", "opencode", "agent"] {
                src = src.child(chip(SharedString::from(format!("skill-src-{s}")), s, d.source == s, true).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(d) = &mut this.overlays.skills.draft {
                        d.source = s.into();
                    }
                    cx.notify();
                })));
            }
            let mut scope = div().flex().gap(px(4.));
            for s in ["user", "project"] {
                let disabled = s == "project" && st.project_root.is_none();
                scope = scope.child(
                    chip(SharedString::from(format!("skill-scope-{s}")), s, d.scope == s, true)
                        .when(disabled, |c| c.opacity(0.4).cursor_default())
                        .when(!disabled, |c| {
                            c.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.overlays.skills.draft {
                                    d.scope = s.into();
                                }
                                cx.notify();
                            }))
                        }),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().child(eyebrow("Source").mb(px(6.))).child(src))
                .child(div().child(eyebrow("Scope").mb(px(6.))).child(scope))
                .into_any_element()
        } else {
            let (fg, bg) = tag_colors(&d.source);
            div().flex().items_center().gap(px(6.)).child(tag(&d.source, fg, bg)).child(tag(&d.scope, theme::zinc_400(), theme::surface_lighter())).into_any_element()
        };

        let mut tools = div().flex().flex_wrap().gap(px(6.)).items_center();
        for (i, t) in d.allowed_tools.iter().enumerate() {
            let name = t.clone();
            tools = tools.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(theme::base())
                    .border_1()
                    .border_color(theme::border())
                    .text_size(px(11.))
                    .font_family(theme::FONT_MONO)
                    .text_color(theme::zinc_400())
                    .child(t.clone())
                    .child(
                        div()
                            .id(("skill-tool-x", i))
                            .text_color(theme::zinc_600())
                            .hover(|s| s.text_color(theme::red_400()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.overlays.skills.draft {
                                    d.allowed_tools.retain(|x| *x != name);
                                }
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::X).size(px(11.))),
                    ),
            );
        }
        tools = if st.adding_tool {
            tools.child(
                div().w(px(80.)).px(px(8.)).py(px(2.)).rounded(px(4.)).bg(theme::base()).border_1().border_color(tokens::violet_500()).child(
                    Input::new(&inputs.tool).appearance(false).p_0().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_200()),
                ),
            )
        } else {
            tools.child(
                div()
                    .id("skill-add-tool")
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_dashed()
                    .border_color(theme::border_light())
                    .text_size(px(11.))
                    .text_color(theme::zinc_600())
                    .hover(|s| s.text_color(tokens::violet_300()).border_color(tokens::violet_300()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.overlays.skills.adding_tool = true;
                        if let Some(i) = &this.overlays.skills.inputs {
                            i.tool.update(cx, |s, cx| s.focus(window, cx));
                        }
                        cx.notify();
                    }))
                    .child("+ add tool"),
            )
        };

        let can_save = dirty && !st.saving;
        let label = if st.saving { "Saving…" } else if d.is_new { "Create skill" } else { "Save changes" };
        let actions = div()
            .mt_auto()
            .pt(px(14.))
            .border_t_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(10.))
            .when_some(st.error.clone(), |c, e| c.child(div().text_size(px(11.)).text_color(theme::red_400()).child(e)))
            .when(st.confirm_discard, |c| c.child(div().text_size(px(11.)).text_color(theme::amber_400()).child("Press Esc again to discard your changes.")))
            .when(dirty && !st.confirm_discard, |c| c.child(div().text_size(px(11.)).text_color(theme::amber_400()).child("● Unsaved changes")))
            .child(
                div()
                    .id("skill-save")
                    .w_full()
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|b| {
                        if can_save {
                            b.bg(tokens::violet_500()).border_color(tokens::violet_500()).text_color(white()).hover(|s| s.bg(tokens::violet_600())).cursor_pointer()
                        } else {
                            b.bg(theme::surface_lighter()).border_color(theme::border()).text_color(theme::zinc_600())
                        }
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.skills_save(window, cx)))
                    .child(label),
            );

        let right = div()
            .id("skill-meta")
            .w(px(260.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(14.))
            .overflow_y_scroll()
            .child(meta)
            .child(
                div().child(eyebrow("Description").mb(px(6.))).child(
                    div().h(px(90.)).bg(theme::base()).border_1().border_color(theme::border()).rounded(px(6.)).px(px(10.)).py(px(8.)).child(
                        Textarea::new(&inputs.description).appearance(false).p_0().h_full().text_size(px(12.5)).line_height(relative(1.375)).text_color(theme::zinc_200()),
                    ),
                ),
            )
            .child(div().child(eyebrow("Allowed tools").mb(px(6.))).child(tools))
            .child(actions);

        div().flex_1().min_w_0().flex().gap(px(18.)).p(px(16.)).overflow_hidden().child(left).child(right)
    }
}

#[cfg(test)]
mod tests {
    use super::{Filter, Skill, shown, snapshot};

    fn sk(name: &str, scope: &str, source: &str, desc: &str) -> Skill {
        Skill { id: name.into(), name: name.into(), source: source.into(), scope: scope.into(), description: desc.into(), path: String::new() }
    }

    #[test]
    fn shown_filters_and_sorts() {
        let all = vec![sk("zeta", "user", "claude", ""), sk("alpha", "project", "agent", "Deploys things"), sk("alpha", "user", "claude", "")];
        let v = shown(&all, Filter::All, "");
        assert_eq!(v.iter().map(|s| (s.name.as_str(), s.source.as_str())).collect::<Vec<_>>(), vec![("alpha", "agent"), ("alpha", "claude"), ("zeta", "claude")]);
        assert_eq!(shown(&all, Filter::Project, "").len(), 1);
        assert_eq!(shown(&all, Filter::All, "deploy").len(), 1);
    }

    #[test]
    fn snapshot_tracks_tools() {
        assert_ne!(snapshot("a", "", &["Bash".into()], "x"), snapshot("a", "", &[], "x"));
    }
}

#[cfg(feature = "snapshot")]
impl CodibyApp {
    /// Opens the `n`th row of the list as shown.
    pub(crate) fn snapshot_skill(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let st = &self.overlays.skills;
        let id = st.inputs.as_ref().and_then(|i| {
            let q = i.search.read(cx).value().to_string();
            shown(&st.skills, st.filter, &q).get(n).map(|s| s.id.clone())
        });
        if let Some(id) = id {
            self.skills_select(id, window, cx);
        }
    }
}
