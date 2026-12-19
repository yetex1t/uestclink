//! Initializes the desktop window and forwards background events to the UI.

use super::form::Form;
use super::text_input::TextInput;
use super::{Dialog, Event, Host, MainWindow, SYSTEM, events, icons, text_input, worker};
#[cfg(any(target_os = "macos", windows))]
use crate::platform;
use anyhow::Result;
use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, ScrollHandle, Window, WindowBounds,
    WindowOptions,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;

pub(super) struct Desktop {
    pub(super) ui: MainWindow,
    pub(super) form: Form,
    pub(super) fields: [Entity<TextInput>; 2],
    pub(super) root: FocusHandle,
    pub(super) adapter_focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    pub(super) native_frame: bool,
    pub(super) logo: Option<Arc<gpui::RenderImage>>,
}

impl Desktop {
    pub(super) fn new(
        host: Host,
        tx: watch::Sender<worker::Request>,
        events: UnboundedSender<Event>,
        mut rx: UnboundedReceiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        #[cfg(target_os = "macos")]
        window.set_native_titlebar_visibility(false);
        #[cfg(windows)]
        let native_frame = platform::decorate(window);
        #[cfg(not(windows))]
        let native_frame = false;
        #[cfg(windows)]
        if !native_frame {
            window.set_background_appearance(gpui::WindowBackgroundAppearance::Transparent);
        }
        let mut ui = MainWindow::default();
        let mut form = Form::load(host, &mut ui, tx, events);
        form.refresh(&mut ui);
        let root = cx.focus_handle();
        window.focus(&root, cx);
        let weak = cx.weak_entity();
        // Route native close requests through the same save path as the close button.
        window.on_window_should_close(cx, move |window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.handle(events::Command::Close, window, cx)
            });
            false
        });
        // Discard transient menu state on blur and recheck the service when focus returns.
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.ui.menu = None;
                cx.notify();
            } else if this.ui.dialog == Dialog::Closed {
                this.receive(Event::Refresh, window, cx)
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.recv().await {
                if this
                    .update_in(cx, |this, w, cx| this.receive(event, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                // Network notifications do not cover service changes made outside the app.
                cx.background_executor()
                    .timer(Duration::from_secs(12))
                    .await;
                if this
                    .update_in(cx, |this, w, cx| this.receive(Event::Refresh, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            ui,
            form,
            fields: [96, 256].map(|limit| cx.new(|cx| TextInput::new(limit, window, cx))),
            root,
            adapter_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            native_frame,
            logo: None,
        };
        this.sync(window, cx);
        this
    }
}

pub(super) fn options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, gpui::size(gpui::px(514.), gpui::px(649.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_background: if cfg!(windows) {
            gpui::WindowBackgroundAppearance::Opaque
        } else {
            gpui::WindowBackgroundAppearance::Transparent
        },
        // GPUI only enables native minimization on macOS with a titlebar.
        titlebar: cfg!(target_os = "macos").then_some(gpui::TitlebarOptions {
            appears_transparent: true,
            ..Default::default()
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        is_resizable: false,
        #[cfg(target_os = "macos")]
        app_id: Some(platform::IDENTIFIER.into()),
        #[cfg(not(target_os = "macos"))]
        app_id: Some("uestclink".into()),
        ..Default::default()
    }
}

pub(super) fn initialize(cx: &mut App) {
    cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
    text_input::bind(cx);
}

pub fn run() -> Result<()> {
    let (tx, requests) = watch::channel(None);
    let (events, rx) = mpsc::unbounded_channel();
    worker::start(events.clone(), requests)?;
    // Return window creation errors to main after the GPUI event loop exits.
    let error = std::rc::Rc::new(std::cell::RefCell::new(None));
    let failure = error.clone();
    gpui_platform::application()
        .with_assets(icons::Assets)
        .run(move |cx| {
            initialize(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let pending = cx.open_window(options(cx), move |window, cx| {
                cx.new(|cx| Desktop::new(SYSTEM, tx, events, rx, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(e) = pending.await {
                    failure.replace(Some(e));
                    cx.update(|cx| cx.quit());
                    return;
                }

                #[cfg(target_os = "macos")]
                cx.update(|cx| cx.activate(true));
            })
            .detach();
        });
    error.take().map_or(Ok(()), Err)
}
