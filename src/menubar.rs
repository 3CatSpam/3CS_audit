//! An in-window menu bar for platforms without a global one (Windows).
//! It renders the very same `Menu` list that macOS shows in its menu bar, so both platforms
//! always offer the same commands. Set `THREECS_INAPP_MENU=1` to preview it on macOS.

use gpui::{
    Action, AnchoredPositionMode, App, Context, Div, FontWeight, Global, InteractiveElement, IntoElement, Menu, MenuItem,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point,
    prelude::FluentBuilder, px, relative,
};

use crate::theme::Theme;

pub fn enabled() -> bool {
    cfg!(not(target_os = "macos")) || std::env::var_os("THREECS_INAPP_MENU").is_some()
}

/// The menus as last built by `set_menus`.
pub struct InAppMenus(pub Vec<Menu>);
impl Global for InAppMenus {}

enum Entry {
    Separator,
    Item { name: SharedString, action: Box<dyn Action>, checked: bool, disabled: bool },
    Sub { name: SharedString, entries: Vec<Entry> },
}

fn entries(items: &[MenuItem]) -> Vec<Entry> {
    items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Separator => Some(Entry::Separator),
            MenuItem::Submenu(m) => Some(Entry::Sub { name: m.name.clone(), entries: entries(&m.items) }),
            MenuItem::SystemMenu(_) => None,
            MenuItem::Action { name, action, checked, disabled, .. } => {
                Some(Entry::Item { name: name.clone(), action: action.boxed_clone(), checked: *checked, disabled: *disabled })
            }
        })
        .collect()
}

#[derive(Default)]
pub struct MenuBar {
    open: Option<usize>,
    sub: Option<usize>,
}

impl MenuBar {
    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        self.sub = None;
        cx.notify();
    }

    fn shortcut(action: &dyn Action, window: &Window, cx: &App) -> Option<String> {
        let text = window.keystroke_text_for(action, cx);
        (text != action.name()).then_some(text)
    }

    fn panel(&self, t: &Theme, id: &'static str, entries: &[Entry], depth: usize, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let max_h = window.viewport_size().height - px(60.);
        let mut list = t
            .surface(div())
            .id(id)
            .min_w(px(220.))
            .max_h(max_h)
            .overflow_y_scroll()
            .py_1()
            .bg(t.ground)
            .text_sm()
            .font_weight(FontWeight::NORMAL)
            .shadow_lg()
            // Clicks on the panel must not also reach the click-away backdrop below it.
            .occlude();
        for (j, entry) in entries.iter().enumerate() {
            list = list.child(match entry {
                Entry::Separator => div().my_1().h(px(1.)).bg(t.line).into_any_element(),
                Entry::Item { name, action, checked, disabled } => {
                    let action = action.boxed_clone();
                    let shortcut = Self::shortcut(&*action, window, cx);
                    let row = div()
                        .id(("menu-item", depth * 1000 + j))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(5.))
                        .child(div().w(px(12.)).text_color(t.accent).child(if *checked { "✓" } else { "" }))
                        .child(div().flex_1().child(name.clone()))
                        .when_some(shortcut, |row, s| row.child(div().pl_4().text_xs().text_color(t.muted).child(s)));
                    if *disabled {
                        row.text_color(t.muted).into_any_element()
                    } else {
                        row.cursor_pointer()
                            .hover(|s| s.bg(t.accent.opacity(0.16)))
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered && depth == 0 && this.sub.is_some() {
                                    this.sub = None;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close(cx);
                                window.dispatch_action(action.boxed_clone(), cx);
                            }))
                            .into_any_element()
                    }
                }
                Entry::Sub { name, entries: inner } => {
                    let open = depth == 0 && self.sub == Some(j);
                    div()
                        .id(("menu-sub", j))
                        .relative()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(5.))
                        .cursor_pointer()
                        .when(open, |row| row.bg(t.accent.opacity(0.16)))
                        .hover(|s| s.bg(t.accent.opacity(0.16)))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && this.sub != Some(j) {
                                this.sub = Some(j);
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sub = Some(j);
                            cx.notify();
                        }))
                        .child(div().w(px(12.)))
                        .child(div().flex_1().child(name.clone()))
                        .child(div().text_color(t.muted).child("›"))
                        .when(open, |row| {
                            row.child(
                                div().absolute().top_0().left(relative(1.)).child(
                                    deferred(anchored().snap_to_window().child(self.panel(t, "menu-subpanel", inner, depth + 1, window, cx)))
                                        .with_priority(3),
                                ),
                            )
                        })
                        .into_any_element()
                }
            });
        }
        list
    }

    pub fn render_bar(&mut self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let menus: Vec<(SharedString, Vec<Entry>)> = cx
            .try_global::<InAppMenus>()
            .map(|m| m.0.iter().map(|menu| (menu.name.clone(), entries(&menu.items))).collect())
            .unwrap_or_default();
        let mut bar = div().flex().items_center().gap_1().h(px(30.)).px_2().flex_none().border_b_1().border_color(t.line).text_sm();
        // macOS preview only: GPUI content starts under the titlebar there.
        if cfg!(target_os = "macos") {
            bar = bar.mt(px(28.));
        }
        for (i, (name, list)) in menus.iter().enumerate() {
            let open = self.open == Some(i);
            let mut title = div()
                .id(("menu-title", i))
                .relative()
                .px_2()
                .py(px(3.))
                .rounded(px(t.control_radius.min(6.)))
                .cursor_pointer()
                .when(open, |el| el.bg(t.accent.opacity(0.18)))
                .hover(|s| s.bg(t.accent.opacity(0.12)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open = if this.open == Some(i) { None } else { Some(i) };
                    this.sub = None;
                    cx.notify();
                }))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    // Like native menu bars: once one menu is open, hovering switches menus.
                    if *hovered && this.open.is_some() && this.open != Some(i) {
                        this.open = Some(i);
                        this.sub = None;
                        cx.notify();
                    }
                }))
                .child(name.clone());
            if open {
                title = title.child(
                    div()
                        .absolute()
                        .top(relative(1.))
                        .left_0()
                        .child(deferred(anchored().snap_to_window().child(self.panel(t, "menu-panel", list, 0, window, cx))).with_priority(2)),
                );
            }
            bar = bar.child(title);
        }
        if self.open.is_some() {
            // Clicking anywhere else closes the menu.
            let size = window.viewport_size();
            bar = bar.child(
                deferred(
                    anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(
                        div()
                            .id("menu-backdrop")
                            .w(size.width)
                            .h(size.height)
                            .occlude()
                            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.close(cx))),
                    ),
                )
                .with_priority(1),
            );
        }
        bar
    }
}

impl Render for MenuBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::app::theme_for(window, cx);
        self.render_bar(&t, window, cx)
    }
}
