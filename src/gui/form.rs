//! Maintains connection drafts and coordinates account and service changes.

use super::presentation::{self, NetworkStatus, ServiceState};
use super::worker::{Probe, Request};
use super::{Choice, Dialog, Event, Field, Host, MainWindow};
use crate::config::{self, Kind, Settings};
use crate::i18n::TEXTS;
use crate::net::{self, Adapter, Binding};
use crate::service::Action;
use crate::status::{LinkError, ServiceStatus};
use anyhow::Result;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

pub(super) struct Form {
    host: Host,
    kind: Kind,
    // Switching connection types must preserve unsaved edits in both forms.
    drafts: [Settings; 2],
    dirty: [bool; 2],
    saved_kind: Kind,
    probes: watch::Sender<Request>,
    events: UnboundedSender<Event>,
    pub(super) closing: bool,
}

impl Form {
    pub(super) fn load(
        host: Host,
        ui: &mut MainWindow,
        probes: watch::Sender<Request>,
        events: UnboundedSender<Event>,
    ) -> Self {
        ui.set_language(TEXTS.saved_mode(&(host.directory)()));
        // The shared selection restores the last connection type even without autofill.
        let mut last = (host.read)(None).ok();
        let kind = last.as_ref().map_or(Kind::Wired, |s| s.profile().kind);
        let drafts = Kind::ALL.map(|k| {
            // Use the shared record only for the connection type it describes.
            let s = (host.read)(Some(k))
                .ok()
                .or_else(|| if kind == k { last.take() } else { None });
            let s = s
                .filter(|s| s.matches_kind(k))
                .unwrap_or_else(|| Settings::for_kind(k));
            if s.remember_login {
                s
            } else {
                s.without_credentials()
            }
        });
        let form = Self {
            host,
            kind,
            drafts,
            dirty: [false; 2],
            saved_kind: kind,
            probes,
            events,
            closing: false,
        };
        form.fill(ui);
        form
    }

    pub(super) fn reload(&mut self, ui: &mut MainWindow) {
        self.cancel_probe();
        *self = Self::load(self.host, ui, self.probes.clone(), self.events.clone());
    }

    fn draft(&self) -> &Settings {
        &self.drafts[self.kind as usize]
    }

    fn capture(&mut self, ui: &MainWindow) {
        // A failed service read clears the password field. Preserve the previous draft.
        if ui.failed {
            return;
        }
        let s = &mut self.drafts[self.kind as usize];
        if s.username == ui.username && s.password == ui.password && s.remember_login == ui.remember
        {
            return;
        }
        s.username.clone_from(&ui.username);
        s.password.clone_from(&ui.password);
        s.remember_login = ui.remember;
        self.dirty[self.kind as usize] = true;
    }

    /// An untouched draft may just be a fallback after a failed credential read.
    pub(super) fn save(&mut self, ui: &MainWindow) -> Result<()> {
        self.capture(ui);
        if self.saved_kind == self.kind && !self.dirty.contains(&true) {
            return Ok(());
        }
        for k in Kind::ALL {
            if !self.dirty[k as usize] {
                continue;
            }
            let s = &self.drafts[k as usize];
            if s.remember_login {
                (self.host.save)(Some(k), s)?
            } else {
                (self.host.save)(Some(k), &s.without_credentials())?
            }
        }
        // The shared record tracks the last selection without duplicating saved credentials.
        if !ui.failed {
            (self.host.save)(None, &self.draft().without_credentials())?
        }
        // Clear the flags only after all writes succeed so a failed save can be retried.
        self.dirty = [false; 2];
        self.saved_kind = self.kind;
        Ok(())
    }

    fn fill(&self, ui: &mut MainWindow) {
        let s = self.draft();
        ui.kind = self.kind as usize;
        ui.profile = ui.profiles[ui.kind]
            .iter()
            .position(|row| row.id == s.profile)
            .unwrap_or_default();
        ui.username = s.username.as_str().into();
        ui.password = s.password.as_str().into();
        ui.remember = s.remember_login;
        ui.reveal = false;
    }

    /// Use the same adapter snapshot for the menu and its connectivity check.
    pub(super) fn choices(
        &self,
        ui: &mut MainWindow,
        cards: &[Adapter],
    ) -> Result<Binding, LinkError> {
        let id = &self.draft().adapter_id;
        let link = self.draft().profile().binding(cards, id);
        let mut items = vec![Choice::new(ui.tr("adapter.automatic"))];
        for card in cards.iter().filter(|a| a.kind == self.kind) {
            let label = presentation::adapter_label(ui.lang, card);
            if !ui.failed && id.is_empty() && link.as_ref().is_ok_and(|link| link.id == card.id) {
                // Show the current adapter without replacing the empty ID that enables switching.
                items[0].extra.clone_from(&label);
            }
            items.push(Choice {
                id: card.id.clone(),
                ..Choice::new(label)
            });
        }
        ui.adapter = items
            .iter()
            .position(|row| net::same_id(&row.id, id))
            .unwrap_or_else(|| {
                // Keep a missing manual binding until the user explicitly changes it.
                items.push(Choice {
                    id: id.clone(),
                    ..Choice::new(ui.tr("adapter.missing"))
                });
                items.len() - 1
            });
        // Never let a click or Enter commit a new device at the previous row index.
        if ui.menu == Some(1)
            && !ui
                .adapters
                .iter()
                .map(|row| &row.id)
                .eq(items.iter().map(|row| &row.id))
        {
            ui.menu = None;
        }
        ui.adapters = items;
        link
    }

    fn cancel_probe(&self) {
        self.probes
            .send_if_modified(|pending| pending.take().is_some());
    }

    pub(super) fn refresh_network(&self, ui: &mut MainWindow) {
        let status = match self.choices(ui, &(self.host.adapters)()) {
            _ if ui.failed => NetworkStatus::CheckFailed,
            Err(error) => NetworkStatus::from_link(error, self.kind),
            Ok(_) if self.probes.is_closed() => NetworkStatus::CheckFailed,
            Ok(link) => {
                let profile = self.draft().profile();
                // Retain the running check across timer ticks and unrelated route changes.
                self.probes.send_if_modified(|pending| {
                    if pending
                        .as_ref()
                        .is_some_and(|p| p.link == link && p.profile.id == profile.id)
                    {
                        return false;
                    }
                    *pending = Some(Arc::new(Probe { link, profile }));
                    true
                });
                ui.network = NetworkStatus::CheckingNetwork;
                return;
            }
        };
        self.cancel_probe();
        ui.network = status;
    }

    /// Accepts a queued result only if the form still owns the original request.
    pub(super) fn finish_probe(
        &self,
        ui: &mut MainWindow,
        probe: &Arc<Probe>,
        state: NetworkStatus,
    ) -> bool {
        // Switching away and back can produce the same link with a different request.
        let current = self
            .probes
            .send_if_modified(|pending| pending.take_if(|p| Arc::ptr_eq(p, probe)).is_some());
        if current {
            ui.network = state;
        }
        current
    }

    /// Reconciles the form with the installed service before probing its network.
    pub(super) fn refresh(&mut self, ui: &mut MainWindow) {
        if ui.busy() || self.closing {
            return;
        }
        let mut detail = String::new();
        let state = match (self.host.status)(self.kind) {
            Ok(ServiceStatus::Missing) => {
                if ui.failed {
                    self.fill(ui);
                } else if ui.service != ServiceState::Reported(ServiceStatus::Missing) {
                    ui.reveal = false;
                }
                ui.failed = false;
                ServiceState::Reported(ServiceStatus::Missing)
            }
            Ok(state) => {
                // Avoid rereading credentials on every poll once the service loads.
                if ui.failed || !ui.installed() {
                    match (self.host.read_service)(self.kind) {
                        Ok(mut saved) if saved.validate(self.kind).is_ok() => {
                            // Preserve the user's autofill preference.
                            saved.remember_login = ui.remember;
                            self.drafts[self.kind as usize] = saved;
                            self.fill(ui);
                            ui.failed = false;
                        }
                        _ => {
                            ui.password.clear();
                            ui.reveal = false;
                            detail = ui.tr("status.settingsError");
                            ui.failed = true;
                        }
                    }
                }
                ServiceState::Reported(state)
            }
            Err(e) => {
                detail = TEXTS.error(ui.lang, &e);
                ui.reveal = false;
                ServiceState::ServiceError
            }
        };
        ui.service_detail = detail;
        ui.service = state;
        self.refresh_network(ui);
    }

    pub(super) fn pick(&mut self, ui: &mut MainWindow, menu: usize, index: usize) {
        if ui.busy() {
            return;
        }
        let (rows, selected) = ui.choices(menu);
        let Some(row) = rows.get(index) else {
            return;
        };
        self.capture(ui);
        if matches!(menu, 1 | 2) && selected != index {
            self.dirty[self.kind as usize] = true;
        }
        let s = &mut self.drafts[self.kind as usize];
        match menu {
            0 => {
                let Some(&next) = Kind::ALL.get(index) else {
                    return;
                };
                self.kind = next;
                ui.service = ServiceState::Checking;
                ui.failed = false;
                self.fill(ui)
            }
            1 => s.adapter_id.clone_from(&row.id),
            2 => {
                s.profile.clone_from(&row.id);
                ui.profile = index;
            }
            3 => {
                let Some(mode) = TEXTS.modes().get(index) else {
                    return;
                };
                ui.set_language(index as i32);
                if config::atomic_write(
                    &(self.host.directory)().join("language.txt"),
                    mode.as_bytes(),
                )
                .is_err()
                {
                    ui.show_dialog(Dialog::Error, "app.title", "dialog.saveLanguageError");
                }
            }
            _ => return,
        }
        self.refresh(ui);
    }

    pub(super) fn execute(&mut self, ui: &mut MainWindow, action: Action) {
        self.capture(ui);
        let k = self.kind;
        // Deleting or resetting a service never needs a copy of the credentials.
        let mut settings = Settings::default();
        if action == Action::Create {
            let draft = self.draft();
            // A manual adapter must exist, but neither mode requires a live link.
            if !draft.adapter_id.is_empty()
                && net::find(&(self.host.adapters)(), k, &draft.adapter_id).is_err()
            {
                self.cancel_probe();
                ui.network = NetworkStatus::from_link(LinkError::Unavailable, k);
                ui.show_dialog(
                    Dialog::Validation(Field::Adapter),
                    "app.title",
                    ui.network.key(),
                );
                return;
            }
            settings = draft.clone();
            settings.username = settings.username.trim().into();
            if settings.validate(k).is_err() {
                let field = if settings.username.is_empty() {
                    Field::Username
                } else {
                    Field::Password
                };
                ui.show_dialog(
                    Dialog::Validation(field),
                    "app.title",
                    "dialog.credentialsRequired",
                );
                return;
            }
            // The service needs credentials even when form autofill is off.
            settings.remember_login = false;
        }
        self.cancel_probe();
        ui.reveal = false;
        ui.service = ServiceState::Changing(action);
        let label = format!("{} {}", ui.tr("app.title"), ui.connections[ui.kind].label);
        let events = self.events.clone();
        let change = self.host.change;
        let language = ui.lang;
        // The service manager may block while a process starts or stops.
        std::thread::spawn(move || {
            let result =
                change(action, k, &settings, &label).map_err(|e| TEXTS.error(language, &e));
            let _ = events.send(Event::Completed(action, result));
        });
    }
}
