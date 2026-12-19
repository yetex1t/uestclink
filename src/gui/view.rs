//! Layout in logical pixels, matching the fixed-size desktop form.

use super::events::Command;
use super::presentation::{NetworkStatus, ServiceState};
use super::{Choice, Desktop, Dialog, text_input};
use crate::status::ServiceStatus;
use gpui::prelude::*;
use gpui::{
    App, BoxShadow, Context, DevicePixels, Div, FontWeight, KeyDownEvent, MouseButton, Role,
    SharedString, Stateful, Svg, SvgSize, TextStyle, Toggled, Window, WindowControlArea,
};

enum StatusRow {
    Network,
    Service,
}

const TEXT: u32 = 0x19222f;
const INK: u32 = 0x14181f;
const MUTED: u32 = 0x6c7584;
const BLUE: u32 = 0x0067da;
const BORDER: u32 = 0xbcc5d3;
const ICON: u32 = 0x474e5a;
const SMALL: f32 = 14.67;
const FONT: &str = if cfg!(windows) {
    "Microsoft YaHei UI"
} else if cfg!(target_os = "macos") {
    "PingFang SC"
} else {
    "sans-serif"
};

fn focus_ring() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(gpui::px(0.), gpui::px(0.), gpui::rgb(0xe8f2ff).into())
            .spread_radius(gpui::px(1.)),
    ]
}

fn at(x: f32, y: f32, w: f32, h: f32) -> Div {
    gpui::div()
        .absolute()
        .left(gpui::px(x))
        .top(gpui::px(y))
        .w(gpui::px(w))
        .h(gpui::px(h))
        .flex()
        .items_center()
}

fn heading(x: f32, y: f32, w: f32, h: f32, text: String) -> Div {
    at(x, y, w, h)
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::rgb(INK))
        .child(gpui::div().truncate().child(text))
}

fn icon(name: &'static str, w: f32, h: f32) -> Svg {
    gpui::svg()
        .path(name)
        .text_color(gpui::rgb(TEXT))
        .w(gpui::px(w))
        .h(gpui::px(h))
        .flex_none()
}

impl Desktop {
    // Rasterize the original vector at the current monitor's device-pixel size.
    fn prepare_logo(&mut self, window: &Window, cx: &App) {
        let side = DevicePixels::from((23. * window.scale_factor()).round() as i32);
        if self
            .logo
            .as_ref()
            .is_none_or(|image| image.size(0).width != side)
        {
            let renderer = cx.svg_renderer();
            let svg = renderer
                .parse_svg(include_bytes!("../../assets/icons/logo.svg"))
                .expect("embedded logo");
            self.logo = Some(
                renderer
                    .render_parsed(&svg, SvgSize::ExactSize(gpui::size(side, side)))
                    .expect("logo raster"),
            );
        }
    }

    fn logo(&self) -> Div {
        at(14., 9., 23., 23.).child(
            gpui::img(
                self.logo
                    .as_ref()
                    .expect("the logo is loaded before rendering")
                    .clone(),
            )
            .size_full(),
        )
    }
}

fn divider(width: f32) -> Div {
    at(1., 41., width - 2., 1.).bg(gpui::rgb(0xe4e4e4))
}

fn frame(x: f32, y: f32, w: f32, enabled: bool, active: bool) -> Div {
    at(x + 1., y + 1., w - 2., 42.)
        .rounded(gpui::px(7.))
        .border_1()
        .border_color(gpui::rgb(if active { BLUE } else { BORDER }))
        .bg(gpui::rgb(if enabled { 0xffffff } else { 0xf7f9fc }))
        .when(active, |d| d.shadow(focus_ring()))
        .when(enabled && !active, |d| {
            d.hover(|d| d.border_color(gpui::rgb(0x798daa)))
        })
}

impl Choice {
    fn accessible_label(&self) -> String {
        if self.extra.is_empty() {
            self.label.clone()
        } else {
            format!("{} · {}", self.label, self.extra)
        }
    }
}

/// Uses the same two-column layout for the selected value and the menu rows.
fn option(item: &Choice, color: u32, menu: usize) -> Div {
    // Keep the interface identifier visible when an adapter name is too long.
    let text = || {
        gpui::div()
            .truncate()
            .when(menu == 1, |d| d.text_ellipsis_middle())
    };
    gpui::div()
        .flex()
        .items_center()
        .justify_between()
        .flex_1()
        .min_w_0()
        .gap(gpui::px(14.))
        .text_color(gpui::rgb(color))
        .child(text().flex_none().max_w_full().child(item.label.clone()))
        .when(!item.extra.is_empty(), |d| {
            d.child(
                text()
                    .min_w_0()
                    .text_right()
                    .text_size(gpui::px(13.8))
                    .text_color(gpui::rgb(MUTED))
                    .child(item.extra.clone()),
            )
        })
}

impl Desktop {
    fn hit(&self, d: Div, cmd: Command, label: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let enabled = self.ui.control_enabled(cmd);
        d.id(SharedString::from(format!("{cmd:?}")))
            .role(Role::Button)
            .aria_label(label)
            .when(enabled, |d| {
                d.cursor_pointer()
                    .when(
                        !matches!(
                            cmd,
                            Command::Confirm
                                | Command::Dismiss
                                | Command::Pick(_)
                                | Command::HideMenu
                        ),
                        |d| d.focusable().tab_stop(true),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.handle(cmd, w, cx);
                    }))
            })
    }

    fn caption(&self, x: f32, cmd: Command, cx: &mut Context<Self>) -> Stateful<Div> {
        let min = cmd == Command::Minimize;
        let group = if min {
            "minimize"
        } else if cmd == Command::Close {
            "close"
        } else {
            "dismiss"
        };
        let enabled = self.ui.control_enabled(cmd);
        let d = at(x, 1., if min { 48. } else { 39. }, 39.)
            .justify_center()
            .group(group)
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(gpui::px(33.))
                    .rounded(gpui::px(6.))
                    .when(enabled, |d| {
                        d.group_hover(group, |s| {
                            s.bg(gpui::rgb(if min { 0xdee6f2 } else { 0xc42b1c }))
                        })
                    })
                    .child(
                        icon(if min { "min.svg" } else { "close.svg" }, 12., 12.)
                            .text_color(gpui::rgb(ICON))
                            .when(enabled && !min, |d| {
                                d.group_hover(group, |s| s.text_color(gpui::white()))
                            }),
                    ),
            );
        self.hit(
            d,
            cmd,
            self.ui.tr(if min { "app.minimize" } else { "app.close" }),
            cx,
        )
    }

    fn picker(&self, m: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let (x, y, w, key) = [
            (20., 94., 142., "form.connection"),
            (176., 94., 318., "form.adapter"),
            (20., 180., 474., "form.network"),
        ][m];
        let ui = &self.ui;
        let (items, i) = ui.choices(m);
        let item = &items[i];
        let label = format!("{} · {}", ui.tr(key), item.accessible_label());
        let opened = ui.menu == Some(m);
        let enabled = ui.available(Command::Open(m));
        let d = frame(x, y, w, enabled, opened)
            .pl(gpui::px(13.))
            .pr(gpui::px(14.))
            .gap(gpui::px(18.))
            .child(option(item, if enabled { TEXT } else { MUTED }, m))
            .child(
                icon("down.svg", 9., 6.)
                    .mt(gpui::px(2.))
                    .text_color(gpui::rgb(if enabled { MUTED } else { 0x969eab })),
            );
        self.hit(d, Command::Open(m), label, cx)
            .role(Role::ComboBox)
            .aria_expanded(opened)
            .when(m == 1 && ui.enabled(Command::Open(m)), |d| {
                d.track_focus(&self.adapter_focus)
            })
            .focus(|s| s.border_color(gpui::rgb(BLUE)).shadow(focus_ring()))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                if matches!(e.keystroke.key.as_str(), "up" | "down" | "f4") {
                    this.handle(Command::Open(m), w, cx);
                    cx.stop_propagation();
                }
            }))
    }

    fn field(&self, i: usize, w: &Window, cx: &mut Context<Self>) -> Div {
        let y = 266. + 86. * i as f32;
        let ui = &self.ui;
        let enabled = ui.editable() && ui.menu.is_none();
        let input = &self.fields[i];
        let focus = input.read(cx).focus_handle.clone();
        let d = frame(20., y, 474., ui.editable(), enabled && focus.is_focused(w))
            .pl(gpui::px(13.))
            .pr(gpui::px(if i == 0 { 13. } else { 51. }))
            .overflow_hidden();
        if enabled {
            d.cursor_text()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                .child(input.clone())
        } else {
            // Render plain labels while the editor must ignore keyboard input.
            let raw = if i == 0 { &ui.username } else { &ui.password };
            let hint = ui.editable() && raw.is_empty();
            let value = if hint {
                ui.tr(if i == 0 {
                    "form.usernameHint"
                } else {
                    "form.passwordHint"
                })
            } else if i == 1 && !ui.reveal {
                text_input::mask(raw)
            } else {
                raw.clone()
            };
            d.text_color(gpui::rgb(if ui.editable() && !hint { TEXT } else { MUTED }))
                .child(gpui::div().truncate().child(value))
        }
    }

    fn eye(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.ui;
        let d = at(451., 358., 32., 32.)
            .justify_center()
            .rounded(gpui::px(5.))
            .when(ui.enabled(Command::Reveal), |d| {
                d.hover(|d| d.bg(gpui::rgb(0xf0f5fc)))
            })
            .child(
                icon(if ui.reveal { "hide.svg" } else { "eye.svg" }, 20., 14.).text_color(
                    gpui::rgb(if !ui.available(Command::Reveal) {
                        0x979da7
                    } else {
                        ICON
                    }),
                ),
            );
        self.hit(
            d,
            Command::Reveal,
            ui.tr(if ui.reveal {
                "form.hidePassword"
            } else {
                "form.showPassword"
            }),
            cx,
        )
        .focus_visible(|d| d.bg(gpui::rgb(0xf0f5fc)))
    }

    fn remember(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let checked = self.ui.remember;
        let enabled = self.ui.available(Command::Remember);
        let label = self.ui.tr("form.rememberLogin");
        let d = at(31., 402., 264., 30.)
            .group("remember")
            .text_color(gpui::rgb(if enabled { TEXT } else { MUTED }))
            .pl(gpui::px(4.))
            .gap(gpui::px(9.))
            .text_size(gpui::px(SMALL))
            .child(
                gpui::div()
                    .size(gpui::px(17.))
                    .rounded(gpui::px(4.))
                    .border_1()
                    .border_color(gpui::rgb(if checked { BLUE } else { BORDER }))
                    .when(enabled && !checked, |d| {
                        d.group_hover("remember", |d| d.border_color(gpui::rgb(0x798daa)))
                    })
                    .flex()
                    .justify_center()
                    .items_center()
                    .when(checked, |d| {
                        d.bg(gpui::rgb(if enabled { BLUE } else { 0x798daa }))
                            .child(icon("check.svg", 10., 7.).text_color(gpui::white()))
                    }),
            )
            .child(label.clone());
        self.hit(d, Command::Remember, label, cx)
            .role(Role::CheckBox)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .focus_visible(|d| d.text_color(gpui::rgb(BLUE)))
    }

    fn status(&self, row: StatusRow) -> Div {
        let ui = &self.ui;
        let (y, key, value, dot) = match row {
            StatusRow::Service => (
                494.,
                "form.status",
                ui.service.key(),
                match ui.service {
                    ServiceState::Reported(ServiceStatus::Running) => 0x176e4b,
                    ServiceState::Reported(ServiceStatus::LoginRejected)
                    | ServiceState::ServiceError => 0xb22222,
                    _ => 0x555b65,
                },
            ),
            StatusRow::Network => (
                445.,
                "form.networkStatus",
                ui.network.key(),
                if ui.network == NetworkStatus::Authenticated {
                    0x176e4b
                } else {
                    0x555b65
                },
            ),
        };
        at(20., y, 474., 41.)
            .rounded(gpui::px(6.))
            .bg(gpui::rgb(0xebf0f8))
            .justify_between()
            .pl(gpui::px(17.))
            .pr(gpui::px(14.))
            .text_color(gpui::rgb(INK))
            .child(ui.tr(key))
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(gpui::px(10.))
                    .child(
                        gpui::div()
                            .size(gpui::px(11.))
                            .rounded_full()
                            .bg(gpui::rgb(dot)),
                    )
                    .child(
                        gpui::div()
                            .max_w(gpui::px(274.))
                            .truncate()
                            .text_color(gpui::rgb(0x555b65))
                            .text_size(gpui::px(SMALL))
                            .child(ui.tr(value)),
                    ),
            )
    }

    fn button(&self, d: Div, cmd: Command, key: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let (bg, fg, hover, down) = if !self.ui.available(cmd) {
            (0xe5e7ec, 0x686e78, 0xe5e7ec, 0xe5e7ec)
        } else {
            match cmd {
                Command::Delete => (0xf6ebed, 0x972530, 0xf6e0e3, 0xe8d7da),
                Command::Cancel => (0xf7f9fc, TEXT, 0xedf2f9, 0xe8f2ff),
                _ => (BLUE, 0xffffff, 0x005cc8, 0x004fae),
            }
        };
        let label = self.ui.tr(key);
        let d = d
            .rounded(gpui::px(6.))
            .justify_center()
            .font_weight(FontWeight::BOLD)
            .bg(gpui::rgb(bg))
            .text_color(gpui::rgb(fg))
            .when(cmd == Command::Cancel, |d| {
                d.border_1().border_color(gpui::rgb(BORDER))
            })
            .hover(move |d| d.bg(gpui::rgb(hover)))
            .child(label.clone());
        self.hit(d, cmd, label, cx)
            .active(move |d| d.bg(gpui::rgb(down)))
            .focus_visible(|s| s.border_1().border_color(gpui::rgb(BLUE)))
    }

    fn footer(&self, cmd: Command, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.ui;
        let (name, label) = match cmd {
            Command::About => ("", ui.tr("about.title")),
            Command::Reset => ("reset.svg", ui.tr("form.reset")),
            _ => ("lang.svg", ui.langs[ui.lang as usize].label.clone()),
        };
        let d = gpui::div()
            .flex()
            .items_center()
            .gap(gpui::px(6.))
            .h(gpui::px(30.))
            .px(gpui::px(5.))
            .rounded(gpui::px(6.))
            .text_size(gpui::px(SMALL))
            .when(ui.enabled(cmd), |d| d.hover(|s| s.bg(gpui::rgb(0xedf2f9))))
            .child(gpui::div().w(gpui::px(16.)).when_else(
                name.is_empty(),
                |d| d.child("@"),
                |d| d.child(icon(name, 16., 16.)),
            ))
            .child(label.clone());
        self.hit(d, cmd, label, cx)
            .focus_visible(|s| s.bg(gpui::rgb(0xedf2f9)))
    }
}

impl Desktop {
    fn menu(&self, m: usize, cx: &mut Context<Self>) -> Div {
        let (items, index) = self.ui.choices(m);
        let row = if m == 3 { 32. } else { 37. };
        let height = (row * items.len() as f32 + 4.).min(364.);
        // The language menu opens upward from the footer.
        let (x, y, width) = [
            (20., 142., 142.),
            (176., 142., 318.),
            (20., 228., 474.),
            (20., 608. - height, 168.),
        ][m];
        let mut list = gpui::div()
            .id("choices")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for (i, item) in items.iter().enumerate() {
            // Moving the keyboard cursor leaves the checkmark on the current selection.
            let selected = i == index;
            let label = item.accessible_label();
            let row = gpui::div().h(gpui::px(row)).w_full().p(gpui::px(4.)).child(
                gpui::div()
                    .size_full()
                    .flex()
                    .items_center()
                    .pl(gpui::px(15.))
                    .pr(gpui::px(8.))
                    .gap(gpui::px(10.))
                    .rounded(gpui::px(5.))
                    .when(m == 3, |d| d.text_size(gpui::px(SMALL)))
                    .when(selected || i == self.ui.cursor, |d| {
                        d.bg(gpui::rgb(0xe8f2ff))
                    })
                    .hover(|d| d.bg(gpui::rgb(0xdaeaff)))
                    .child(option(item, if selected { 0x004d9a } else { TEXT }, m))
                    .child(gpui::div().w(gpui::px(12.)).when(selected, |d| {
                        d.child(icon("check.svg", 12., 9.).text_color(gpui::rgb(BLUE)))
                    })),
            );
            list = list.child(
                self.hit(row, Command::Pick(i), label, cx)
                    .role(Role::ListBoxOption)
                    .aria_selected(selected),
            );
        }
        gpui::div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                self.hit(
                    gpui::div().absolute().inset_0(),
                    Command::HideMenu,
                    self.ui.tr("app.close"),
                    cx,
                )
                .cursor_default(),
            )
            .child(
                at(x, y, width, height)
                    .occlude()
                    .bg(gpui::white())
                    .border_1()
                    .border_color(gpui::rgb(0xc5cdd9))
                    .rounded(gpui::px(8.))
                    .shadow(vec![
                        BoxShadow::new(gpui::px(0.), gpui::px(3.), gpui::rgba(0x16243c26).into())
                            .blur_radius(gpui::px(5.)),
                    ])
                    .p(gpui::px(1.))
                    .child(list),
            )
    }

    fn modal(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.ui;
        let about = ui.dialog == Dialog::About;
        let confirm = matches!(ui.dialog, Dialog::Confirm(_));
        let text: SharedString = ui.message.clone().into();
        let style = TextStyle {
            font_family: FONT.into(),
            ..Default::default()
        };
        // Measure wrapped lines so translated messages fit the dialog.
        let lines = window
            .text_system()
            .shape_text(
                text.clone(),
                gpui::px(16.),
                &[style.to_run(text.len())],
                Some(gpui::px(330.)),
                None,
            )
            .map(|lines| {
                lines
                    .iter()
                    .map(|line| 1 + line.wrap_boundaries().len())
                    .sum::<usize>()
            })
            .unwrap_or(1);
        let (w, h) = if about {
            (384., 295.)
        } else {
            (430., (146. + 24. * lines as f32).clamp(170., 370.))
        };
        let left = if about { 18. } else { 48. };
        let mut panel = at((514. - w) / 2., (649. - h) / 2., w, h)
            .bg(gpui::white())
            .rounded(gpui::px(10.))
            .border_1()
            .border_color(gpui::rgb(0x8999ae))
            .shadow(vec![
                BoxShadow::new(gpui::px(0.), gpui::px(5.), gpui::rgba(0x16243c40).into())
                    .blur_radius(gpui::px(12.)),
            ])
            .child(heading(left, 0., w - left - 51., 41., ui.caption.clone()))
            .child(divider(w))
            .child(self.caption(w - 49., Command::Dismiss, cx));
        if about {
            panel = panel
                .child(
                    at(18., 55., 348., 192.)
                        .border_1()
                        .border_color(gpui::rgb(0xe0e6ef))
                        .rounded(gpui::px(12.))
                        .child(heading(13., 9., 320., 29., ui.tr("app.title")))
                        .child(
                            at(13., 49., 320., 18.)
                                .text_size(gpui::px(14.))
                                .child(format!(
                                    "{} {}",
                                    ui.tr("about.version"),
                                    env!("CARGO_PKG_VERSION")
                                )),
                        )
                        .child(
                            at(13., 80., 320., 18.)
                                .text_size(gpui::px(14.))
                                .child(ui.tr("about.copyright")),
                        )
                        .child(
                            at(13., 115., 320., 70.)
                                .items_start()
                                .text_size(gpui::px(14.))
                                .line_height(gpui::px(18.))
                                .text_color(gpui::rgb(MUTED))
                                .child(
                                    gpui::div()
                                        .w(gpui::px(320.))
                                        .child(ui.tr("about.description")),
                                ),
                        ),
                )
                .child(
                    at(0., 247., w, 48.)
                        .justify_center()
                        .text_size(gpui::px(14.))
                        .text_color(gpui::rgb(MUTED))
                        .child(ui.tr("about.builtWith")),
                );
        } else {
            panel = panel
                .child(self.logo())
                .child(
                    at(20., 61., 30., 30.)
                        .rounded_full()
                        .justify_center()
                        .text_size(gpui::px(21.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(gpui::white())
                        .bg(gpui::rgb(match ui.dialog {
                            Dialog::Validation(_) => BLUE,
                            Dialog::Error => 0xc42b1c,
                            _ => 0xd48b00,
                        }))
                        .child(if matches!(ui.dialog, Dialog::Validation(_)) {
                            "i"
                        } else {
                            "!"
                        }),
                )
                .child(
                    at(72., 65., 338., h - 141.)
                        .items_start()
                        .id("message")
                        .overflow_y_scroll()
                        .child(
                            gpui::div()
                                .w(gpui::px(330.))
                                .line_height(gpui::px(24.))
                                .child(text),
                        ),
                )
                .child(self.button(
                    at(if confirm { 206. } else { 314. }, h - 56., 96., 36.),
                    Command::Confirm,
                    "dialog.ok",
                    cx,
                ));
            if confirm {
                panel = panel.child(self.button(
                    at(314., h - 56., 96., 36.),
                    Command::Cancel,
                    "dialog.cancel",
                    cx,
                ));
            }
        }
        gpui::div()
            .absolute()
            .inset_0()
            .occlude()
            .id("dialog")
            .role(Role::Dialog)
            .aria_label(ui.caption.clone())
            .child(panel)
    }
}

impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_logo(w, cx);
        let ui = &self.ui;
        let mut page = gpui::div()
            .relative()
            .size_full()
            .overflow_hidden()
            .text_color(gpui::rgb(TEXT))
            .text_size(gpui::px(16.))
            .line_height(gpui::px(24.))
            .font_family(FONT)
            .track_focus(&self.root)
            .on_key_down(cx.listener(Self::key))
            .child(gpui::div().absolute().inset_0().bg(gpui::white()).when(
                !self.native_frame,
                |d| {
                    d.border_1()
                        .border_color(gpui::rgb(0xb9c0cb))
                        .rounded(gpui::px(10.))
                },
            ))
            .child(self.logo())
            .child(heading(48., 0., 355., 41., ui.tr("app.title")))
            .child(
                at(0., 0., 413., 41.).when(ui.dialog == Dialog::Closed, |d| {
                    d.window_control_area(WindowControlArea::Drag)
                        .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                }),
            )
            .child(self.caption(413., Command::Minimize, cx))
            .child(self.caption(465., Command::Close, cx))
            .child(divider(514.));
        for (x, y, width, key) in [
            (23., 62., 142., "form.connection"),
            (179., 62., 318., "form.adapter"),
            (23., 148., 474., "form.network"),
            (23., 234., 474., "form.username"),
            (23., 320., 474., "form.password"),
        ] {
            page = page.child(heading(x, y, width, 29., ui.tr(key)));
        }
        for m in 0..3 {
            page = page.child(self.picker(m, cx));
        }
        page = page
            .child(self.field(0, w, cx))
            .child(self.field(1, w, cx))
            .child(self.eye(cx))
            .child(self.remember(cx))
            .child(self.status(StatusRow::Network))
            .child(
                self.hit(
                    self.status(StatusRow::Service),
                    Command::Detail,
                    ui.tr("form.status"),
                    cx,
                )
                .aria_description(ui.service_detail.clone()),
            )
            .child(self.button(at(20., 553., 231., 42.), Command::Create, "form.create", cx))
            .child(self.button(
                at(263., 553., 231., 42.),
                Command::Delete,
                "form.delete",
                cx,
            ))
            .child(
                at(20., 608., 474., 30.)
                    .gap(gpui::px(8.))
                    .child(self.footer(Command::Open(3), cx))
                    .child(gpui::div().flex_1())
                    .child(self.footer(Command::Reset, cx))
                    .child(self.footer(Command::About, cx)),
            );
        if let Some(m) = ui.menu {
            page = page.child(self.menu(m, cx));
        }
        if ui.dialog != Dialog::Closed {
            page = page.child(self.modal(w, cx));
        }
        page
    }
}
