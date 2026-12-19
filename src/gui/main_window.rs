//! Localized choices and interaction state for the main window.

use super::presentation::{NetworkStatus, ServiceState};
use crate::config::Kind;
use crate::i18n::TEXTS;
use crate::service::Action;
use crate::status::ServiceStatus;

#[derive(Default)]
pub(super) struct Choice {
    // Persist the value behind a row even if its translated label changes.
    pub(super) id: String,
    pub(super) label: String,
    pub(super) extra: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Dialog {
    #[default]
    Closed,
    Confirm(Action),
    About,
    Validation(Field),
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Username,
    Password,
    Adapter,
}

/// Holds the visible form state. `Form` keeps drafts for both connection types.
#[derive(Default)]
pub(super) struct MainWindow {
    pub(super) lang: i32,
    pub(super) kind: usize,
    pub(super) profile: usize,
    pub(super) adapter: usize,
    pub(super) connections: [Choice; 2],
    pub(super) profiles: [Vec<Choice>; 2],
    pub(super) adapters: Vec<Choice>,
    pub(super) langs: Vec<Choice>,
    pub(super) username: String,
    pub(super) password: String,
    pub(super) remember: bool,
    pub(super) reveal: bool,
    // A blank password after a failed service read must not overwrite the draft.
    pub(super) failed: bool,
    pub(super) service: ServiceState,
    pub(super) network: NetworkStatus,
    pub(super) service_detail: String,
    pub(super) dialog: Dialog,
    pub(super) caption: String,
    pub(super) message: String,
    // Menu IDs 0 through 3 map to connection type, adapter, profile, and language.
    pub(super) menu: Option<usize>,
    // Keyboard navigation moves the cursor without committing a selection.
    pub(super) cursor: usize,
}

impl Choice {
    pub(super) fn new(label: String) -> Self {
        Self {
            label,
            ..Self::default()
        }
    }
}

impl MainWindow {
    pub(super) fn tr(&self, key: &str) -> String {
        TEXTS.get(self.lang, key).to_owned()
    }

    pub(super) fn set_language(&mut self, mode: i32) {
        self.lang = mode;
        self.connections =
            Kind::ALL.map(|kind| Choice::new(self.tr(&format!("connection.{}", kind.id()))));
        self.profiles = Kind::ALL.map(|kind| {
            kind.profiles()
                .map(|profile| {
                    let id = profile.id;
                    Choice {
                        id: id.to_owned(),
                        label: self.tr(&format!("network.{id}.place")),
                        extra: self.tr(&format!("network.{id}.provider")),
                    }
                })
                .collect()
        });
        self.langs = (0..TEXTS.modes().len())
            .map(|i| {
                Choice::new(if i == 0 {
                    self.tr("language.system")
                } else {
                    TEXTS.get(i as i32, "language.name").into()
                })
            })
            .collect();
    }

    pub(super) fn show_dialog(&mut self, dialog: Dialog, caption: &str, message: &str) {
        self.menu = None;
        self.caption = self.tr(caption);
        self.message = self.tr(message);
        self.dialog = dialog;
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.service, ServiceState::Changing(_))
    }

    pub(super) fn editable(&self) -> bool {
        // Unlock the form only after confirming that the service is absent.
        self.service == ServiceState::Reported(ServiceStatus::Missing)
            && self.dialog == Dialog::Closed
    }

    pub(super) fn installed(&self) -> bool {
        !matches!(
            self.service,
            ServiceState::Checking
                | ServiceState::Reported(ServiceStatus::Missing)
                | ServiceState::ServiceError
        )
    }

    /// Returns menu items and the committed selection in display order.
    pub(super) fn choices(&self, menu: usize) -> (&[Choice], usize) {
        match menu {
            0 => (&self.connections, self.kind),
            1 => (&self.adapters, self.adapter),
            2 => (&self.profiles[self.kind], self.profile),
            _ => (&self.langs, self.lang as usize),
        }
    }
}
