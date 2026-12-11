//! The agents tab: groups of cards plus the group and edit dialogs.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Window, div, px};
use serde_json::Value;

use crate::api::{ApiError, call, fetch};
use crate::components::icons::{IconName, icon};
use crate::components::menu::{Menu, MenuItem};
use crate::components::modal::Overlay;
use crate::components::toast::{ToastInput, ToastKind, toast};
use crate::components::ui::{BtnKind, NoteTone, hint};
use crate::groups::layout_library;
use crate::theme::Theme;
use crate::types::{AgentDef, Layer, Library, LibraryGroup};

use super::agent_form::{AgentForm, AgentFormEvent, AgentFormProps};
use super::cards::{def_card, def_grid, group_section};
use super::group_dialogs::{DeleteGroupDialog, GroupNameDialog};
use super::logic::{group_request, move_text};
use crate::views::create_chat::{CreateChatEvent, CreateChatView};
use crate::views::dialogs::{btn, call_app, note, run_cb, say, say_err};
use crate::views::edit_dialog::{EditDialogProps, EditDialogView};

/// The agents tab: groups of cards plus the group and edit dialogs.
pub struct LibraryEditor {
    lib: Option<Result<Library, ApiError>>,
    menu: Option<String>,
    /// The AI "new agent" chat, shown in place of the list.
    creating: Option<Entity<CreateChatView>>,
    /// The plain "new agent" form, shown in place of the list.
    manual: Option<Entity<AgentForm>>,
}

impl LibraryEditor {
    /// Create / install buttons; the page puts them on the tab row.
    pub fn toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.creating.is_some() || self.manual.is_some() {
            return None;
        }
        let t = Theme::get(cx).clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().flex_1())
                .child(
                    btn("new-group", BtnKind::Plain, false, true, &t)
                        .on_click(
                            cx.listener(|this, _, w, cx| this.open_group_name(None, None, w, cx)),
                        )
                        .child(icon(IconName::FolderPlus, 14.0))
                        .child("New group"),
                )
                .child(
                    btn("new-agent", BtnKind::Light, false, true, &t)
                        .on_click(cx.listener(|this, _, w, cx| this.open_create_chat(w, cx)))
                        .child(icon(IconName::Plus, 14.0))
                        .child("New agent"),
                )
                .into_any_element(),
        )
    }

    /// Build the editor and load the library.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut e = LibraryEditor {
            lib: None,
            menu: None,
            creating: None,
            manual: None,
        };
        e.reload(cx);
        e
    }

    /// Reload the library.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        fetch::<Library, _, _>(cx, "/library".into(), |this, res, cx| {
            this.lib = Some(res);
            cx.notify();
        });
    }

    fn data(&self) -> Option<&Library> {
        self.lib.as_ref().and_then(|l| l.as_ref().ok())
    }

    fn names(&self) -> Vec<String> {
        self.data()
            .map(|l| l.agents.iter().map(|a| a.name.clone()).collect())
            .unwrap_or_default()
    }

    fn reloader(&self, cx: &Context<Self>) -> Rc<dyn Fn(&mut App)> {
        let this = cx.weak_entity();
        Rc::new(move |cx| {
            this.update(cx, |v, cx| v.reload(cx)).ok();
        })
    }

    fn move_agent(
        &mut self,
        agent: String,
        to: Option<LibraryGroup>,
        from: Option<LibraryGroup>,
        cx: &mut Context<Self>,
    ) {
        let (method, route, body) = group_request(&agent, to.as_ref());
        call::<Value, _, _>(cx, method, route, body, move |this, res, cx| match res {
            Err(e) => say_err(cx, e.message),
            Ok(_) => {
                this.reload(cx);
                let reload = this.reloader(cx);
                let (a, f2) = (agent.clone(), from.clone());
                let undo: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| {
                    let (m, r, b) = group_request(&a, f2.as_ref());
                    let reload = reload.clone();
                    call_app(cx, m, r, b, move |_, cx| reload(cx));
                });
                toast(
                    cx,
                    ToastInput {
                        text: move_text(
                            &agent,
                            to.as_ref().map(|g| g.name.as_str()),
                            from.as_ref().map(|g| g.name.as_str()),
                        )
                        .into(),
                        kind: ToastKind::Info,
                        action: Some(("Undo".into(), undo)),
                    },
                );
            }
        });
    }

    fn open_edit(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(def) = self
            .data()
            .and_then(|l| l.agents.iter().find(|a| a.name == name))
            .cloned()
        else {
            return;
        };
        let reload = self.reloader(cx);
        let (r1, r2, r3) = (reload.clone(), reload.clone(), reload);
        let own = def.source == Layer::Global && def.overrides.is_empty();
        let del_name = def.name.clone();
        let props = EditDialogProps {
            customize: def.source == Layer::Builtin,
            current: Some(def),
            hide: !own,
            project_id: None,
            existing_names: self.names(),
            on_saved: Rc::new(move |n, cx| {
                Overlay::close(cx);
                r1(cx);
                say(cx, format!("Saved {n}"));
            }),
            on_ai_applied: Rc::new(move |n, cx| {
                Overlay::close(cx);
                r2(cx);
                say(cx, format!("Updated {n} with AI"));
            }),
            on_delete: Some(Rc::new(move |cx| {
                // Your own agent goes; a built-in one (or your version of it) is hidden.
                let (m, route) = if own {
                    ("DELETE", format!("/library/agents/{del_name}?layer=global"))
                } else {
                    ("POST", format!("/library/agents/{del_name}/hide"))
                };
                let r3 = r3.clone();
                call_app(cx, m, route, None, move |res, cx| match res {
                    Ok(_) => {
                        Overlay::close(cx);
                        r3(cx);
                    }
                    Err(e) => say_err(cx, e.message),
                });
            })),
        };
        let view = cx.new(|cx| EditDialogView::ready(props, window, cx));
        Overlay::open_modal(cx, view.into());
    }

    /// Show the AI chat for a new agent; its events reload, edit, or fall back to the plain form.
    pub(super) fn open_create_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = cx.new(|cx| CreateChatView::new(String::new(), window, cx));
        cx.subscribe_in(&chat, window, |this, _, ev, window, cx| match ev {
            CreateChatEvent::Back => {
                this.creating = None;
                this.reload(cx);
                cx.notify();
            }
            CreateChatEvent::Done(_) => this.reload(cx),
            CreateChatEvent::Open(name) => {
                this.creating = None;
                this.reload(cx);
                this.open_edit(name, window, cx);
                cx.notify();
            }
            CreateChatEvent::Manual => {
                this.creating = None;
                this.show_manual(window, cx);
                cx.notify();
            }
        })
        .detach();
        self.creating = Some(chat);
        cx.notify();
    }

    /// Show the plain new-agent form in place of the list.
    fn show_manual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let props = AgentFormProps {
            agent: None,
            prefill: None,
            generated: None,
            project_id: None,
            existing_names: self.names(),
            customize: false,
            bare: false,
            with_delete: false,
        };
        let form = cx.new(|cx| AgentForm::new(props, window, cx));
        cx.subscribe(&form, |this, _, ev: &AgentFormEvent, cx| match ev {
            AgentFormEvent::Saved(n) => {
                this.manual = None;
                this.reload(cx);
                say(cx, format!("Saved {n}"));
                cx.notify();
            }
            AgentFormEvent::Cancel | AgentFormEvent::Deleted => {
                this.manual = None;
                cx.notify();
            }
            AgentFormEvent::DeleteRequested => {}
        })
        .detach();
        self.manual = Some(form);
        cx.notify();
    }

    fn open_group_name(
        &mut self,
        group: Option<LibraryGroup>,
        for_agent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let taken: Vec<String> = self
            .data()
            .and_then(|l| l.groups.as_ref())
            .map(|gs| {
                gs.iter()
                    .filter(|g| Some(&g.id) != group.as_ref().map(|x| &x.id))
                    .map(|g| g.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let reload = self.reloader(cx);
        let view = cx.new(|cx| GroupNameDialog::new(group, for_agent, taken, reload, window, cx));
        Overlay::open_modal(cx, view.into());
    }

    fn open_delete_group(&mut self, group: LibraryGroup, count: usize, cx: &mut Context<Self>) {
        let reload = self.reloader(cx);
        let view = cx.new(|_| DeleteGroupDialog::new(group, count, reload));
        Overlay::open_modal(cx, view.into());
    }

    fn menu_button(
        &self,
        key: String,
        _t: &Theme,
        items: Vec<MenuItem>,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        Menu::new(items)
            .id(SharedString::from(format!("menu-{key}")))
            .into_any_element()
    }
}

impl Render for LibraryEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx).clone();
        if let Some(form) = self.manual.clone() {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div().flex().child(
                        btn("library-back", BtnKind::Ghost, true, true, &t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.manual = None;
                                cx.notify();
                            }))
                            .child(icon(IconName::ArrowLeft, 13.0))
                            .child("Back to the library"),
                    ),
                )
                .child(form)
                .into_any_element();
        }
        if let Some(chat) = self.creating.clone() {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div().flex().child(
                        btn("library-back", BtnKind::Ghost, true, true, &t)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.creating = None;
                                this.reload(cx);
                                cx.notify();
                            }))
                            .child(icon(IconName::ArrowLeft, 13.0))
                            .child("Back to the library"),
                    ),
                )
                .child(chat)
                .into_any_element();
        }
        let body: AnyElement = match &self.lib {
            None => hint(&t, "Loading…").into_any_element(),
            Some(Err(e)) => note(&t, NoteTone::Bad, e.message.clone()).into_any_element(),
            Some(Ok(lib)) => {
                let groups: &[LibraryGroup] = lib.groups.as_deref().unwrap_or(&[]);
                let layout = layout_library(&lib.agents, groups);
                let mut sections = div().flex().flex_col().gap(px(20.0));
                let mut n = 0usize;
                let mine_groups: Vec<LibraryGroup> =
                    layout.mine.iter().map(|m| m.group.clone()).collect();
                let mut card =
                    |this: &Self, cx: &mut Context<Self>, def: &AgentDef| -> AnyElement {
                        n += 1;
                        let cur = layout
                            .mine
                            .iter()
                            .find(|g| g.group.agents.contains(&def.name))
                            .map(|g| g.group.clone());
                        let mut items: Vec<MenuItem> = mine_groups
                            .iter()
                            .map(|g| {
                                let is_cur = cur.as_ref().is_some_and(|c| c.id == g.id);
                                let (agent, to, from) = (def.name.clone(), g.clone(), cur.clone());
                                let mut it = MenuItem::new(
                                    g.name.clone(),
                                    run_cb(cx, move |v: &mut Self, _, cx| {
                                        v.menu = None;
                                        if !is_cur {
                                            v.move_agent(
                                                agent.clone(),
                                                Some(to.clone()),
                                                from.clone(),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    }),
                                );
                                if is_cur {
                                    it.icon = Some(IconName::Check);
                                }
                                it
                            })
                            .collect();
                        let agent = def.name.clone();
                        let mut new_group = MenuItem::new(
                            "New group…",
                            Rc::new({
                                let this_ = cx.weak_entity();
                                move |w: &mut Window, cx: &mut App| {
                                    let agent = agent.clone();
                                    this_
                                        .update(cx, |v, cx| {
                                            v.menu = None;
                                            v.open_group_name(None, Some(agent), w, cx);
                                        })
                                        .ok();
                                }
                            }),
                        );
                        new_group.icon = Some(IconName::Plus);
                        items.push(new_group);
                        if let Some(c) = cur.clone() {
                            let agent = def.name.clone();
                            let mut rm = MenuItem::new(
                                "Remove from group",
                                run_cb(cx, move |v: &mut Self, _, cx| {
                                    v.menu = None;
                                    v.move_agent(agent.clone(), None, Some(c.clone()), cx);
                                    cx.notify();
                                }),
                            );
                            rm.icon = Some(IconName::X);
                            items.push(rm);
                        }
                        let menu = this.menu_button(format!("card-{}", def.name), &t, items, cx);
                        let name = def.name.clone();
                        let weak = cx.weak_entity();
                        def_card(&t, ("def", n), def, None, Some(menu), move |w, cx| {
                            weak.update(cx, |v, cx| v.open_edit(&name, w, cx)).ok();
                        })
                    };
                for m in &layout.mine {
                    let g = m.group.clone();
                    let (g1, g2) = (g.clone(), g.clone());
                    let count = m.list.len();
                    let mut rename = MenuItem::new(
                        "Rename",
                        Rc::new({
                            let weak = cx.weak_entity();
                            move |w: &mut Window, cx: &mut App| {
                                let g1 = g1.clone();
                                weak.update(cx, |v, cx| {
                                    v.menu = None;
                                    v.open_group_name(Some(g1), None, w, cx);
                                })
                                .ok();
                            }
                        }),
                    );
                    rename.icon = Some(IconName::Pencil);
                    let mut del = MenuItem::new(
                        "Delete group",
                        run_cb(cx, move |v: &mut Self, _, cx| {
                            v.menu = None;
                            v.open_delete_group(g2.clone(), count, cx);
                        }),
                    );
                    del.icon = Some(IconName::Trash);
                    del.danger = true;
                    let menu =
                        self.menu_button(format!("group-{}", g.id), &t, vec![rename, del], cx);
                    let mut cards: Vec<AnyElement> = Vec::new();
                    if m.list.is_empty() {
                        cards.push(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .min_h(px(96.0))
                                .rounded(t.radius)
                                .border_1()
                                .border_dashed()
                                .border_color(t.border2)
                                .text_color(t.text_dim)
                                .child("No agents yet")
                                .child(hint(&t, "Use Move to group on any agent."))
                                .into_any_element(),
                        );
                    }
                    for def in &m.list {
                        cards.push(card(self, cx, def));
                    }
                    sections = sections.child(group_section(
                        &t,
                        &g.name,
                        m.list.len(),
                        Some(menu),
                        def_grid(&t, window, cards),
                    ));
                }
                for (group, list) in &layout.rest {
                    let cards: Vec<AnyElement> = list.iter().map(|d| card(self, cx, d)).collect();
                    sections = sections.child(group_section(
                        &t,
                        group,
                        list.len(),
                        None,
                        def_grid(&t, window, cards),
                    ));
                }
                sections.into_any_element()
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(t.gap)
            .child(body)
            .into_any_element()
    }
}
