//! Exercises the desktop with in-memory settings and simulated service operations.

use super::form::Form;
use super::presentation::{self, NetworkStatus, ServiceState};
use super::{Dialog, Event, Field, Host, MainWindow, events, text_input};
use crate::config::{Kind, Settings};
use crate::net::Adapter;
use crate::service::Action;
use crate::status::ServiceStatus;
use anyhow::Result;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::sync::watch;

use crate::net::Route;
use crate::status::LinkError;

// No service, credential or user preference operations can reach the host in UI tests.
pub(super) mod fixture {
    static SERVICE: std::sync::Mutex<Option<Settings>> = std::sync::Mutex::new(None);
    use super::*;
    use std::path::PathBuf;
    pub fn user_dir() -> PathBuf {
        PathBuf::from("target/ui-fixture")
    }

    pub fn read_user(_: Option<Kind>) -> Result<Settings> {
        anyhow::bail!("no saved settings")
    }

    pub fn read_service(_: Kind) -> Result<Settings> {
        SERVICE
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no service"))
    }

    pub fn write_user(_: Option<Kind>, _: &Settings) -> Result<()> {
        Ok(())
    }

    pub fn change(op: Action, _: Kind, settings: &Settings, _: &str) -> Result<()> {
        let mut current = SERVICE.lock().unwrap();
        *current = (op == Action::Create).then(|| settings.clone());
        Ok(())
    }

    pub fn status(_: Kind) -> Result<ServiceStatus> {
        Ok(if SERVICE.lock().unwrap().is_some() {
            ServiceStatus::Running
        } else {
            ServiceStatus::Missing
        })
    }

    pub fn adapters() -> Vec<Adapter> {
        vec![Adapter {
            id: "test0".into(),
            display_id: "12".into(),
            name: "Ethernet".into(),
            kind: Kind::Wired,
            up: true,
            physical: Some(true),
            ip: Some([192, 0, 2, 1].into()),
            routes: vec![Route::default_v4(0)],
        }]
    }
}

fn host() -> Host {
    Host {
        directory: fixture::user_dir,
        read: fixture::read_user,
        save: fixture::write_user,
        read_service: fixture::read_service,
        change: fixture::change,
        status: fixture::status,
        adapters: fixture::adapters,
    }
}

#[test]
fn input_limits() {
    assert_eq!(text_input::mask("1🦀中"), "●●●");
    assert_eq!(text_input::single_line("1🦀中", 2), "1");
    assert_eq!(text_input::single_line("1🦀中", 3), "1🦀");
    assert_eq!(text_input::single_line("中\n文\r", 96), "中文");
}

#[test]
fn drafts_and_locks() {
    use super::events::Command;
    let mut ui = MainWindow::default();
    let mut form = Form::load(
        Host {
            status: |_| Ok(ServiceStatus::Missing),
            ..host()
        },
        &mut ui,
        watch::channel(None).0,
        mpsc::unbounded_channel().0,
    );
    form.refresh(&mut ui);
    assert!(ui.enabled(Command::Create) && !ui.enabled(Command::Delete));
    ui.username = "wired-user".into();
    form.pick(&mut ui, 2, 2);
    form.pick(&mut ui, 0, 1);
    assert_eq!(ui.username, "");
    assert!(!ui.enabled(Command::Open(2)));
    ui.username = "wireless-user".into();
    form.pick(&mut ui, 0, 0);
    assert_eq!(ui.username, "wired-user");
    assert_eq!(ui.profile, 2);
    form.execute(&mut ui, Action::Create);
    assert_eq!(ui.dialog, Dialog::Validation(Field::Password));
    assert!(!ui.enabled(Command::Reset));
    ui.dialog = Dialog::Closed;
    ui.service = ServiceState::Reported(ServiceStatus::Running);
    assert!(
        ui.enabled(Command::Delete)
            && !ui.enabled(Command::Create)
            && !ui.enabled(Command::Open(1))
    );
}

fn service_form(
    adapters: fn() -> Vec<Adapter>,
    expect_auto: bool,
) -> (Form, MainWindow, UnboundedReceiver<Event>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut ui = MainWindow::default();
    let form = Form::load(
        Host {
            status: |_| Ok(ServiceStatus::Missing),
            adapters,
            change: if expect_auto {
                |op, k, s, _| {
                    anyhow::ensure!(op == Action::Create && s.adapter_id.is_empty());
                    s.validate(k)
                }
            } else {
                |op, k, s, _| {
                    let expected = if k == Kind::Wired { "en1" } else { "en2" };
                    anyhow::ensure!(op == Action::Create && s.adapter_id == expected);
                    s.validate(k)
                }
            },
            ..host()
        },
        &mut ui,
        watch::channel(None).0,
        tx,
    );
    (form, ui, rx)
}

fn offline_adapters() -> Vec<Adapter> {
    [("en1", Kind::Wired), ("en2", Kind::Wifi)]
        .map(|(id, kind)| Adapter {
            id: id.into(),
            display_id: id.into(),
            name: id.into(),
            kind,
            physical: Some(true),
            up: false,
            ip: None,
            routes: vec![],
        })
        .into()
}

fn adapters_waiting_for_ipv4() -> Vec<Adapter> {
    let mut cards = offline_adapters();
    for card in &mut cards {
        card.up = true;
    }
    cards
}

fn connected_adapters() -> Vec<Adapter> {
    let mut cards = adapters_waiting_for_ipv4();
    for card in &mut cards {
        card.ip = Some([192, 0, 2, 1].into());
    }
    cards
}

async fn check_creation(kind: Kind, adapters: fn() -> Vec<Adapter>, index: usize) {
    let (mut form, mut ui, mut rx) = service_form(adapters, index == 0);
    form.pick(&mut ui, 0, kind as usize);
    form.pick(&mut ui, 1, index);
    assert_eq!(ui.adapter, index);
    ui.username = "student".into();
    ui.password = "dummy".into();
    form.execute(&mut ui, Action::Create);
    assert!(ui.busy() && ui.dialog == Dialog::Closed);
    let result = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
    assert!(matches!(
        result,
        Ok(Some(Event::Completed(Action::Create, Ok(()))))
    ));
}

#[tokio::test]
async fn creation_preserves_adapter_selection_online_and_offline() {
    for kind in Kind::ALL {
        for index in [0, 1] {
            check_creation(kind, offline_adapters, index).await;
            check_creation(kind, adapters_waiting_for_ipv4, index).await;
            check_creation(kind, connected_adapters, index).await;
        }
    }
}

#[tokio::test]
async fn automatic_creation_can_wait_for_a_unique_adapter() {
    for kind in Kind::ALL {
        check_creation(kind, Vec::new, 0).await;
        check_creation(
            kind,
            || {
                let mut cards = connected_adapters();
                for mut other in cards.clone() {
                    other.id.push_str("-other");
                    other.ip = Some([192, 0, 2, 2].into());
                    cards.push(other);
                }
                cards
            },
            0,
        )
        .await;
    }
}

#[test]
fn manual_selection_rechecks_that_the_adapter_still_exists() {
    for kind in Kind::ALL {
        let (mut form, mut ui, mut rx) = service_form(offline_adapters, false);
        form.pick(&mut ui, 0, kind as usize);
        let mut cards = offline_adapters();
        for card in &mut cards {
            card.id = "removed".into();
        }
        assert_eq!(form.choices(&mut ui, &cards), Err(LinkError::Disconnected));
        form.pick(&mut ui, 1, 1);
        ui.username = "student".into();
        ui.password = "dummy".into();
        form.execute(&mut ui, Action::Create);
        let key = match kind {
            Kind::Wired => "status.wiredAdapterUnavailable",
            Kind::Wifi => "status.wifiAdapterUnavailable",
        };
        assert_eq!(ui.message, ui.tr(key));
        assert!(!ui.busy() && rx.try_recv().is_err());
    }
}

#[test]
fn manual_selection_still_requires_credentials() {
    for kind in Kind::ALL {
        let (mut form, mut ui, mut rx) = service_form(offline_adapters, false);
        form.pick(&mut ui, 0, kind as usize);
        form.pick(&mut ui, 1, 1);
        form.execute(&mut ui, Action::Create);
        assert_eq!(ui.message, ui.tr("dialog.credentialsRequired"));
        assert!(!ui.busy() && rx.try_recv().is_err());
    }
}

#[test]
fn adapter_labels_preserve_one_interface_identifier() {
    let mut card = fixture::adapters().pop().unwrap();
    for (name, id, expected) in [
        ("以太网", "12", "以太网 (12)"),
        ("Wi-Fi", "en0", "Wi-Fi (en0)"),
        ("以太网转换器(en3)", "en3", "以太网转换器 (en3)"),
        ("USB（en3）", "en3", "USB (en3)"),
        ("USB (en3) (en3)", "en3", "USB (en3)"),
        ("en3", "en3", "en3"),
        ("Ethernet", "", "Ethernet"),
        ("", "enp3s0", "以太网 (enp3s0)"),
    ] {
        card.name = name.into();
        card.display_id = id.into();
        assert_eq!(presentation::adapter_label(1, &card), expected);
    }
    assert_eq!(presentation::adapter_label(2, &card), "Ethernet (enp3s0)");
    card.kind = Kind::Wifi;
    card.display_id = "wlp2s0".into();
    assert_eq!(presentation::adapter_label(1, &card), "Wi-Fi (wlp2s0)");
}

#[test]
fn editing_one_connection_does_not_overwrite_the_other() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    let mut ui = MainWindow::default();
    let mut form = Form::load(
        Host {
            save: |kind, settings| {
                match kind {
                    Some(Kind::Wifi) => anyhow::bail!("untouched Wi-Fi preferences"),
                    Some(Kind::Wired) => {
                        anyhow::ensure!(settings.profile == "dorm-mobile");
                        WRITES.fetch_add(1, Ordering::Relaxed);
                    }
                    None => {
                        anyhow::ensure!(settings.password.is_empty());
                    }
                }
                Ok(())
            },
            ..host()
        },
        &mut ui,
        watch::channel(None).0,
        mpsc::unbounded_channel().0,
    );
    form.pick(&mut ui, 2, 2);
    form.save(&ui).unwrap();
    form.save(&ui).unwrap();
    assert_eq!(WRITES.load(Ordering::Relaxed), 1);
}

#[test]
fn changed_adapter_rows_cannot_redirect_a_pending_selection() {
    let (form, mut ui, _) = service_form(offline_adapters, true);
    let mut cards = connected_adapters();
    cards[1].kind = Kind::Wired;
    let _ = form.choices(&mut ui, &cards);
    ui.menu = Some(1);
    ui.cursor = 1;
    cards[0].up = false;
    let _ = form.choices(&mut ui, &cards);
    assert_eq!(ui.menu, Some(1));
    cards.remove(0);
    let _ = form.choices(&mut ui, &cards);
    assert!(ui.menu.is_none());
}

#[test]
fn invalid_saved_profile_does_not_block_the_displayed_default() {
    let mut ui = MainWindow::default();
    let mut form = Form::load(
        Host {
            read: |_| {
                let mut settings = Settings::for_kind(Kind::Wired);
                settings.profile = "removed".into();
                Ok(settings)
            },
            change: |_, kind, settings, _| settings.validate(kind),
            ..host()
        },
        &mut ui,
        watch::channel(None).0,
        mpsc::unbounded_channel().0,
    );
    form.refresh(&mut ui);
    ui.username = "student".into();
    ui.password = "dummy".into();
    form.execute(&mut ui, Action::Create);
    assert!(ui.busy());
}

#[test]
fn a_closed_probe_channel_does_not_leave_the_form_checking_forever() {
    let (form, mut ui, _) = service_form(connected_adapters, true);
    form.refresh_network(&mut ui);
    assert_eq!(ui.network.key(), "status.networkCheckFailed");
}

#[test]
fn unreadable_service_does_not_probe_or_erase_the_user_draft() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static RUNNING: AtomicBool = AtomicBool::new(true);
    let (tx, requests) = watch::channel(None);
    let mut ui = MainWindow::default();
    let mut form = Form::load(
        Host {
            read: |_| {
                let mut saved = Settings::for_kind(Kind::Wired);
                saved.remember_login = true;
                saved.password = "draft".into();
                Ok(saved)
            },
            status: |_| {
                Ok(if RUNNING.load(Ordering::Relaxed) {
                    ServiceStatus::Running
                } else {
                    ServiceStatus::Missing
                })
            },
            read_service: |_| anyhow::bail!("unavailable"),
            ..host()
        },
        &mut ui,
        tx,
        mpsc::unbounded_channel().0,
    );
    form.refresh(&mut ui);
    assert!(ui.failed && ui.password.is_empty());
    assert!(!requests.has_changed().unwrap());
    RUNNING.store(false, Ordering::Relaxed);
    form.refresh(&mut ui);
    assert!(ui.editable() && !ui.reveal);
    assert_eq!(ui.password, "draft");
    assert!(requests.borrow().is_some());
}

#[test]
fn refresh_uses_the_displayed_adapter_for_the_probe() {
    let (tx, mut requests) = watch::channel(None);
    let mut ui = MainWindow::default();
    let mut form = Form::load(
        Host {
            status: |_| Ok(ServiceStatus::Missing),
            ..host()
        },
        &mut ui,
        tx,
        mpsc::unbounded_channel().0,
    );
    form.refresh(&mut ui);
    let pending = requests.borrow_and_update().clone().unwrap();
    assert_eq!(pending.link.id, "test0");
    assert_eq!(ui.adapters[0].label, ui.tr("adapter.automatic"));
    assert_eq!(ui.adapters[0].extra, "Ethernet (12)");
    assert_eq!(ui.adapters[0].extra, ui.adapters[1].label);

    // No Wi-Fi adapter exists. The worker must cancel the Ethernet check.
    form.pick(&mut ui, 0, Kind::Wifi as usize);
    assert!(requests.borrow().is_none());
    assert!(!form.finish_probe(&mut ui, &pending, NetworkStatus::Authenticated));
    assert_eq!(ui.network, NetworkStatus::NoWifiAdapter);
}

#[test]
fn refresh_reuses_only_an_unfinished_probe_for_the_same_selection() {
    let (tx, mut requests) = watch::channel(None);
    let mut ui = MainWindow::default();
    let mut form = Form::load(host(), &mut ui, tx, mpsc::unbounded_channel().0);
    form.refresh_network(&mut ui);
    let first = requests.borrow_and_update().clone().unwrap();
    form.refresh_network(&mut ui);
    assert!(!requests.has_changed().unwrap());

    // Two profiles can share both the adapter and the gateway address.
    form.pick(&mut ui, 2, 1);
    let second = requests.borrow_and_update().clone().unwrap();
    assert_eq!(first.link, second.link);
    assert_ne!(first.profile.id, second.profile.id);
    form.pick(&mut ui, 2, 0);
    let current = requests.borrow_and_update().clone().unwrap();
    assert!(!form.finish_probe(&mut ui, &first, NetworkStatus::Rejected));
    assert!(!form.finish_probe(&mut ui, &second, NetworkStatus::Rejected));
    assert_eq!(ui.network, NetworkStatus::CheckingNetwork);
    assert!(form.finish_probe(&mut ui, &current, NetworkStatus::Authenticated));
    assert_eq!(ui.network, NetworkStatus::Authenticated);

    form.refresh_network(&mut ui);
    assert!(requests.borrow().is_some());
}

#[tokio::test]
async fn delete_and_reset_do_not_send_credentials_to_the_service_manager() {
    for action in [Action::Delete, Action::Reset] {
        let (tx, mut events) = mpsc::unbounded_channel();
        let mut ui = MainWindow::default();
        let mut form = Form::load(
            Host {
                change: |_, _, settings, _| {
                    anyhow::ensure!(settings.username.is_empty() && settings.password.is_empty());
                    Ok(())
                },
                ..host()
            },
            &mut ui,
            watch::channel(None).0,
            tx,
        );
        ui.username = "student".into();
        ui.password = "dummy".into();
        form.execute(&mut ui, action);
        assert_eq!(ui.service, ServiceState::Changing(action));
        assert!(!ui.enabled(events::Command::Create));
        assert!(matches!(events.recv().await, Some(Event::Completed(op, Ok(()))) if op == action));
    }
}

#[test]
fn automatic_selection_follows_the_active_adapter() {
    for kind in Kind::ALL {
        let (mut form, mut ui, _) = service_form(offline_adapters, true);
        form.pick(&mut ui, 0, kind as usize);
        ui.service = ServiceState::Reported(ServiceStatus::Running);
        let mut cards = offline_adapters();
        for (i, card) in cards.iter_mut().enumerate() {
            card.kind = kind;
            card.up = true;
            card.ip = Some([192, 0, 2, i as u8 + 1].into());
        }
        for active in [0, 1] {
            cards[active].routes = vec![Route::default_v4(10)];
            cards[1 - active].routes = vec![Route::default_v4(50)];
            let link = form.choices(&mut ui, &cards).unwrap();
            assert_eq!(link.id, cards[active].id);
            assert_eq!(Some(link.ip), cards[active].ip);
            assert_eq!(ui.adapter, 0);
            assert_eq!(ui.adapters[0].label, ui.tr("adapter.automatic"));
            assert_eq!(ui.adapters[0].extra, cards[active].name);
        }
        cards[1].up = false;
        assert_eq!(form.choices(&mut ui, &cards).unwrap().id, "en1");
        assert_eq!(ui.adapters[0].extra, "en1");
        cards[0].up = false;
        assert_eq!(form.choices(&mut ui, &cards), Err(LinkError::Disconnected));
        assert_eq!(ui.adapters[0].label, ui.tr("adapter.automatic"));
        assert!(ui.adapters[0].extra.is_empty());
    }
}

// Run with a real graphics backend but no service manager, probes or user credentials.
#[cfg(feature = "gui-tests")]
#[test]
#[ignore = "requires a graphical session"]
fn desktop_roundtrip() {
    use super::{Desktop, desktop, icons, worker};
    use crate::i18n::TEXTS;
    use anyhow::ensure;
    use gpui::{
        AnyWindowHandle, AppContext, AsyncApp, EntityInputHandler, KeyDownEvent, Keystroke,
        MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
    };
    use std::sync::Arc;
    fn frame(handle: AnyWindowHandle, cx: &mut AsyncApp, name: &str) -> Result<()> {
        handle.update(cx, |root, w, cx| -> Result<()> {
            if !name.is_empty() {
                // Keep synthetic snapshots independent of the physical mouse position.
                w.dispatch_event(
                    PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position: gpui::point(gpui::px(10.), gpui::px(50.)),
                        pressed_button: None,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            }
            w.draw(cx).clear(cx);
            if !name.is_empty() {
                let image = w.render_to_image()?;
                image.save(format!("target/{name}.png"))?;
                let (right, bottom) = (image.width() - 1, image.height() - 1);
                // Sample flat fills away from text, borders and popup shadows.
                let sample = |x: f32, y: f32| {
                    image
                        .get_pixel(
                            (x * w.scale_factor()).round() as u32,
                            (y * w.scale_factor()).round() as u32,
                        )
                        .0
                };
                if matches!(name, "empty" | "about" | "about-zh" | "delete") {
                    ensure!(
                        sample(30., 114.) == [247, 249, 252, 255],
                        "{name}: active picker behind modal"
                    );
                    ensure!(
                        sample(35., 574.) == [229, 231, 236, 255],
                        "{name}: active button behind modal"
                    );
                }
                if name == "preview" || name == "menu" {
                    ensure!(
                        sample(30., 114.) == [255; 4],
                        "{name}: unexpectedly locked picker"
                    );
                    ensure!(
                        sample(35., 574.) == [0, 103, 218, 255],
                        "{name}: disabled Create action"
                    );
                }
                // This image is the client surface before DWM composition.
                // The native frame needs solid white all the way to its edge,
                // while a GPUI-drawn frame needs transparent outer corners.
                let native = root
                    .downcast::<Desktop>()
                    .ok()
                    .unwrap()
                    .read(cx)
                    .native_frame;
                if native {
                    ensure!(
                        image.get_pixel(right / 2, 0).0 == [255; 4],
                        "{name}: duplicate top border"
                    );
                }
                for (x, y) in [(0, 0), (right, 0), (0, bottom), (right, bottom)] {
                    ensure!(
                        if native {
                            image.get_pixel(x, y).0 == [255; 4]
                        } else {
                            image.get_pixel(x, y)[3] == 0
                        },
                        "{name}: unexpected window corner at {x},{y}"
                    );
                }
                ensure!(
                    image.get_pixel(right / 2, bottom / 2)[3] == 255,
                    "{name}: translucent interior"
                );
            }
            Ok(())
        })?
    }

    fn click(handle: AnyWindowHandle, cx: &mut AsyncApp, x: f32, y: f32) -> Result<()> {
        frame(handle, cx, "")?;
        handle.update(cx, |_, w, cx| {
            let position = gpui::point(gpui::px(x), gpui::px(y));
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                }),
                cx,
            );
        })
    }

    async fn exercise(cx: &mut AsyncApp) -> Result<()> {
        let (events, rx) = mpsc::unbounded_channel();
        let mut opts = cx.update(|cx| desktop::options(cx));
        opts.focus = false;
        let window = cx
            .open_window(opts, move |w, cx| {
                cx.new(|cx| Desktop::new(host(), watch::channel(None).0, events, rx, w, cx))
            })
            .await?;
        let handle = window.into();
        window.update(cx, |d, w, cx| {
            d.ui.set_language(1);
            assert_eq!(d.form.choices(&mut d.ui, &[]), Err(LinkError::Missing));
            d.ui.network = NetworkStatus::Authenticated;
            let stale = Arc::new(worker::Probe {
                link: crate::net::Binding {
                    id: "old".into(),
                    ip: [192, 0, 2, 1].into(),
                },
                profile: &crate::portal::PROFILES[0],
            });
            d.receive(Event::Probed(stale, NetworkStatus::Rejected), w, cx);
            // Check the stale result before activation can start a fresh probe.
            assert_eq!(d.ui.network, NetworkStatus::Authenticated);
            d.sync(w, cx);
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        window.update(cx, |_, w, _| {
            let size = w.viewport_size();
            assert!(
                (size.width - gpui::px(514.)).abs() <= gpui::px(1.)
                    && (size.height - gpui::px(649.)).abs() <= gpui::px(1.),
                "{size:?}"
            );
        })?;
        frame(handle, cx, "preview")?;
        // Match the original project's English startup snapshot at desktop DPI.
        window.update(cx, |d, w, cx| {
            d.ui.set_language(2);
            d.form.refresh(&mut d.ui);
            d.sync(w, cx);
        })?;
        frame(handle, cx, "frame")?;
        window.update(cx, |d, w, cx| {
            d.ui.set_language(1);
            d.form.refresh(&mut d.ui);
            d.ui.network = NetworkStatus::Authenticated;
            d.sync(w, cx);
        })?;
        click(handle, cx, 130., 204.)?;
        for key in ["down", "escape"] {
            frame(handle, cx, "")?;
            handle.update(cx, |_, w, cx| {
                w.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            })?;
        }
        ensure!(window.read_with(cx, |d, _| d.ui.menu.is_none()
            && d.ui.profile == 0
            && d.ui.cursor == 1)?);

        macro_rules! check {
            ($d:ident,$condition:expr) => {
                ensure!(
                    window.read_with(cx, |$d, _| $condition)?,
                    stringify!($condition)
                );
            };
        }

        click(handle, cx, 454., 623.)?;
        check!(d, d.ui.dialog == Dialog::About && !d.ui.editable());
        frame(handle, cx, "about-zh")?;
        click(handle, cx, 435., 197.)?;
        check!(d, d.ui.dialog == Dialog::Closed);
        click(handle, cx, 80., 286.)?;
        check!(d, d.ui.editable());
        window.update(cx, |d, w, cx| {
            assert!(d.fields[0].read(cx).focus_handle.is_focused(w))
        })?;
        frame(handle, cx, "focused")?;
        click(handle, cx, 472., 374.)?;
        check!(d, d.ui.reveal);
        click(handle, cx, 49., 417.)?;
        check!(d, d.ui.remember);
        click(handle, cx, 117., 576.)?;
        check!(
            d,
            d.ui.dialog == Dialog::Validation(Field::Username)
                && !d.ui.editable()
                && !d.ui.available(events::Command::Remember)
        );
        frame(handle, cx, "empty")?;
        window.update(cx, |d, w, cx| d.handle(events::Command::Dismiss, w, cx))?;
        click(handle, cx, 130., 204.)?;
        check!(d, d.ui.menu == Some(2));
        frame(handle, cx, "menu")?;
        click(handle, cx, 80., 321.)?;
        check!(d, d.ui.profile == 2);
        window.update(cx, |d, w, cx| {
            for (field, text) in d.fields.iter().zip(["202600001", "example"]) {
                field.update(cx, |f, cx| f.replace_text_in_range(None, text, w, cx));
            }
        })?;
        click(handle, cx, 79., 375.)?;
        frame(handle, cx, "revealed")?;
        window.update(cx, |d, w, cx| {
            d.fields[1].update(cx, |field, cx| field.set_selected_text_range(0..7, w, cx));
        })?;
        frame(handle, cx, "selected")?;
        click(handle, cx, 81., 110.)?;
        click(handle, cx, 73., 200.)?;
        check!(d, d.ui.kind == 1 && d.ui.username.is_empty());
        frame(handle, cx, "wireless")?;
        click(handle, cx, 81., 110.)?;
        click(handle, cx, 73., 160.)?;
        check!(
            d,
            d.ui.kind == 0 && d.ui.username == "202600001" && d.ui.profile == 2
        );
        click(handle, cx, 56., 621.)?;
        check!(d, d.ui.menu == Some(3));
        frame(handle, cx, "language")?;
        click(handle, cx, 55., 590.)?;
        check!(d, d.ui.lang == 2);
        ensure!(TEXTS.saved_mode(&fixture::user_dir()) == 2);
        for op in [Action::Create, Action::Delete, Action::Reset] {
            match op {
                Action::Create => click(handle, cx, 113., 575.)?,
                Action::Delete => {
                    window.update(cx, |d, _, cx| {
                        d.ui.network = NetworkStatus::Authenticated;
                        cx.notify();
                    })?;
                    frame(handle, cx, "english")?;
                    click(handle, cx, 454., 623.)?;
                    frame(handle, cx, "about")?;
                    click(handle, cx, 424., 197.)?;
                    click(handle, cx, 367., 576.)?;
                    check!(d, d.ui.dialog == Dialog::Confirm(Action::Delete));
                    frame(handle, cx, "delete")?;
                    handle.update(cx, |_, w, cx| {
                        w.dispatch_event(
                            PlatformInput::KeyDown(KeyDownEvent {
                                keystroke: Keystroke::parse("enter").unwrap(),
                                is_held: false,
                                prefer_character_input: false,
                            }),
                            cx,
                        );
                    })?;
                    check!(d, d.ui.dialog == Dialog::Closed && !d.ui.busy());
                    click(handle, cx, 367., 576.)?;
                }
                Action::Reset => click(handle, cx, 366., 620.)?,
            }
            if op != Action::Create {
                check!(d, d.ui.dialog == Dialog::Confirm(op));
                click(handle, cx, 295., 380.)?;
            }
            for _ in 0..100 {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
                if !window.read_with(cx, |d, _| d.ui.busy())? {
                    break;
                }
            }
            check!(d, !d.ui.busy() && d.ui.dialog == Dialog::Closed);
            check!(
                d,
                d.ui.service
                    == ServiceState::Reported(if op == Action::Create {
                        ServiceStatus::Running
                    } else {
                        ServiceStatus::Missing
                    })
            );
        }
        check!(d, d.ui.username.is_empty() && d.ui.password.is_empty());
        Ok(())
    }
    let outcome = std::rc::Rc::new(std::cell::RefCell::new(None));
    let result = outcome.clone();
    gpui_platform::application()
        .with_assets(icons::Assets)
        .run(move |cx| {
            desktop::initialize(cx);
            cx.spawn(async move |cx| {
                result.replace(Some(exercise(cx).await));
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    outcome.take().unwrap().unwrap();
}

#[test]
fn unavailable_saved_adapter_and_unreadable_service() {
    use super::events::Command;
    let mut ui = MainWindow::default();
    let mut form = Form::load(
        Host {
            read: |_| {
                let mut s = Settings::for_kind(Kind::Wired);
                s.adapter_id = "removed".into();
                s.remember_login = true;
                s.password = "old".into();
                Ok(s)
            },
            status: |_| Ok(ServiceStatus::Running),
            read_service: |_| anyhow::bail!("unavailable"),
            ..host()
        },
        &mut ui,
        watch::channel(None).0,
        mpsc::unbounded_channel().0,
    );
    form.refresh(&mut ui);
    assert_eq!(ui.adapters[ui.adapter].label, ui.tr("adapter.missing"));
    assert!(ui.failed && ui.password.is_empty() && ui.enabled(Command::Detail));
    assert!(
        !ui.enabled(Command::Reveal)
            && !ui.enabled(Command::Remember)
            && !ui.enabled(Command::Create)
    );
    assert!(ui.enabled(Command::Delete));
}
