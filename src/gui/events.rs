//! Dispatch the same commands from keyboard, pointer and native close requests.

use super::presentation::ServiceState;
use super::{Desktop, Dialog, Event, Field, MainWindow};
use crate::service::Action;
use gpui::{Context, KeyDownEvent, ScrollHandle, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Open(usize),
    Pick(usize),
    HideMenu,
    Remember,
    Reveal,
    Create,
    Delete,
    Reset,
    About,
    Detail,
    Confirm,
    Dismiss,
    Minimize,
    Close,
    Cancel,
}

impl MainWindow {
    // Alt+F4 dismisses a modal, but the frame's close button stays disabled.
    pub(super) fn control_enabled(&self, cmd: Command) -> bool {
        self.enabled(cmd) && (cmd != Command::Close || self.dialog == Dialog::Closed)
    }

    pub(super) fn enabled(&self, cmd: Command) -> bool {
        if self.menu.is_some() {
            return matches!(cmd, Command::Pick(_) | Command::HideMenu | Command::Close);
        }
        self.available(cmd)
    }

    // A popup captures input but leaves the underlying form visually enabled.
    // A modal dialog locks the entire form, including its credential fields.
    pub(super) fn available(&self, cmd: Command) -> bool {
        if self.dialog != Dialog::Closed {
            return matches!(
                cmd,
                Command::Confirm | Command::Dismiss | Command::Cancel | Command::Close
            );
        }
        if self.busy() {
            return cmd == Command::Minimize;
        }
        match cmd {
            Command::Create | Command::Open(1) => self.editable(),
            Command::Open(2) => self.editable() && self.kind == 0,
            Command::Delete => self.installed(),
            Command::Remember => !self.failed,
            Command::Reveal => {
                self.editable() || (self.installed() && !self.failed && !self.password.is_empty())
            }
            Command::Detail => !self.service_detail.is_empty(),
            Command::Confirm
            | Command::Dismiss
            | Command::Cancel
            | Command::Pick(_)
            | Command::HideMenu => false,
            _ => true,
        }
    }
}

impl Desktop {
    /// Copies only user edits so untouched fields cannot overwrite a refreshed draft.
    fn capture(&mut self, cx: &mut Context<Self>) {
        for (input, text) in self
            .fields
            .iter()
            .zip([&mut self.ui.username, &mut self.ui.password])
        {
            input.update(cx, |field, _| {
                if std::mem::take(&mut field.edited) {
                    *text = field.content.to_string();
                }
            });
        }
    }

    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ui = &self.ui;
        window.set_window_title(&ui.tr("app.title"));
        for (i, field) in self.fields.iter().enumerate() {
            let value = if i == 0 { &ui.username } else { &ui.password };
            let hint = if i == 0 {
                "form.usernameHint"
            } else {
                "form.passwordHint"
            };
            field.update(cx, |field, cx| {
                field.set(
                    value,
                    i == 1 && !ui.reveal,
                    ui.tr(hint),
                    ui.tr(if i == 0 {
                        "form.username"
                    } else {
                        "form.password"
                    }),
                );
                cx.notify();
            });
        }
        // Move focus out of the editor before routing keys to the menu or dialog.
        if ui.dialog != Dialog::Closed || ui.menu.is_some() || ui.busy() {
            window.focus(&self.root, cx);
        }
        cx.notify();
    }

    pub(super) fn receive(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            // A canceled check may already have queued its result before the selection changed.
            Event::Probed(probe, state) => {
                if self.form.finish_probe(&mut self.ui, &probe, state) {
                    cx.notify();
                }
                return;
            }
            Event::Refresh => {
                self.capture(cx);
                self.form.refresh(&mut self.ui);
            }
            Event::Completed(action, result) => {
                let ui = &mut self.ui;
                if result.is_ok() && action == Action::Reset {
                    self.form.reload(ui);
                }
                // Even a failed operation may have changed the installed service.
                ui.service = ServiceState::Checking;
                self.form.refresh(ui);
                if let Err(error) = result {
                    let title = match action {
                        Action::Create => "dialog.createError",
                        Action::Delete => "dialog.deleteError",
                        Action::Reset => "dialog.resetError",
                    };
                    ui.show_dialog(Dialog::Error, title, &error);
                }
            }
        }
        let ui = &mut self.ui;
        if !ui.editable() && matches!(ui.menu, Some(1 | 2)) {
            ui.menu = None;
        }
        self.sync(window, cx);
    }

    pub(super) fn handle(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ui.enabled(cmd) {
            return;
        }
        self.capture(cx);
        let ui = &mut self.ui;
        let form = &mut self.form;
        match cmd {
            Command::Minimize => window.minimize_window(),
            Command::Close if ui.dialog == Dialog::Closed => {
                if form.save(ui).is_ok() {
                    window.remove_window();
                    return;
                }
                // Suspend refreshes until the user dismisses the save error.
                form.closing = true;
                ui.show_dialog(Dialog::Error, "app.title", "dialog.saveLoginError");
            }
            Command::Open(m) => {
                if m == 1 {
                    form.refresh_network(ui);
                }
                ui.menu = Some(m);
                ui.cursor = ui.choices(m).1;
                self.scroll = ScrollHandle::new();
                self.scroll.scroll_to_item(ui.cursor);
            }
            Command::HideMenu => ui.menu = None,
            Command::Pick(i) => {
                if let Some(m) = ui.menu.take() {
                    form.pick(ui, m, i);
                }
            }
            Command::Remember => ui.remember = !ui.remember,
            Command::Reveal => {
                ui.reveal = !ui.reveal;
                if ui.editable() {
                    window.focus(&self.fields[1].read(cx).focus_handle.clone(), cx);
                }
            }
            Command::Create => form.execute(ui, Action::Create),
            Command::Delete => ui.show_dialog(
                Dialog::Confirm(Action::Delete),
                "form.delete",
                "dialog.confirmDelete",
            ),
            Command::Reset => ui.show_dialog(
                Dialog::Confirm(Action::Reset),
                "form.reset",
                "dialog.confirmReset",
            ),
            Command::About => ui.show_dialog(Dialog::About, "about.title", ""),
            Command::Detail => {
                let detail = ui.service_detail.clone();
                ui.show_dialog(Dialog::Error, "form.status", &detail);
            }
            Command::Confirm | Command::Dismiss | Command::Cancel | Command::Close => {
                // Clear the old dialog first so a validation error can open a new one.
                let dismissed = std::mem::take(&mut ui.dialog);
                if form.closing {
                    window.remove_window();
                    return;
                }
                match dismissed {
                    Dialog::Confirm(action) if cmd == Command::Confirm => form.execute(ui, action),
                    Dialog::Validation(field) => {
                        let focus = match field {
                            Field::Username => &self.fields[0].read(cx).focus_handle,
                            Field::Password => &self.fields[1].read(cx).focus_handle,
                            Field::Adapter => &self.adapter_focus,
                        };
                        window.focus(&focus.clone(), cx);
                    }
                    _ => (),
                }
            }
        }
        self.sync(window, cx);
    }

    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        #[cfg(target_os = "macos")]
        if e.keystroke.modifiers.platform && matches!(key, "w" | "q" | "m") {
            self.handle(
                if key == "m" {
                    Command::Minimize
                } else {
                    Command::Close
                },
                w,
                cx,
            );
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.ui.dialog != Dialog::Closed {
            // Enter must never confirm deletion or reset.
            if matches!(key, "enter" | "escape") {
                self.handle(Command::Dismiss, w, cx);
            }
        } else if let Some(m) = self.ui.menu {
            match key {
                "escape" | "tab" => self.handle(Command::HideMenu, w, cx),
                "enter" | "space" => self.handle(Command::Pick(self.ui.cursor), w, cx),
                "down" | "up" => {
                    let last = self.ui.choices(m).0.len().saturating_sub(1);
                    self.ui.cursor = self
                        .ui
                        .cursor
                        .saturating_add_signed(if key == "down" { 1 } else { -1 })
                        .min(last);
                    self.scroll.scroll_to_item(self.ui.cursor);
                    cx.notify();
                }
                _ => return,
            }
        } else if key == "tab" {
            if e.keystroke.modifiers.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
        } else if key == "enter" && self.fields[0].read(cx).focus_handle.is_focused(w) {
            w.focus(&self.fields[1].read(cx).focus_handle.clone(), cx);
        } else {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
    }
}
