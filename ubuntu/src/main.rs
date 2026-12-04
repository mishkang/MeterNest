mod assets;
pub mod codex_binary;
#[path = "../../app/src/error.rs"]
mod error;
mod locale;
mod monitor;
mod state;
mod tray;
#[path = "../../app/src/util.rs"]
mod util;

use gtk::{gdk, gio, glib, prelude::*};
use serde_json::{json, Value};
use state::{Monitor, Preferences, Source};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix};

pub enum Event {
    Result(state::ResultEvent),
    Ipc(View, Value),
    TogglePanel { x: i32, y: i32 },
    ShowPanel,
    Settings,
    Refresh,
    Quit,
}

#[derive(Clone, Copy)]
pub enum View {
    Panel,
    Settings,
}

impl View {
    fn path(self) -> &'static str {
        match self {
            Self::Panel => "/codex-monitor/panel.html",
            Self::Settings => "/settings/index.html",
        }
    }
}

struct Window {
    native: gtk::ApplicationWindow,
    web: WebView,
    present_when_ready: bool,
}

struct Desktop {
    app: gtk::Application,
    panel: Option<Window>,
    settings: Option<Window>,
    monitor: Monitor,
    runtime: tokio::runtime::Runtime,
    send: mpsc::Sender<Event>,
    tray: tray::TrayState,
}

fn main() -> glib::ExitCode {
    let app = gtk::Application::new(
        Some("com.meternest.desktop"),
        gio::ApplicationFlags::HANDLES_COMMAND_LINE,
    );
    app.connect_command_line(move |app, command| {
        let args = command.arguments();
        let tray_only = args.iter().any(|s| s == "--tray-only");
        if let Some(current) = ACTIVE.with(|active| active.borrow().clone()) {
            if !tray_only {
                current.borrow_mut().show(View::Panel, None);
            }
            return 0;
        }
        let Ok(runtime) = tokio::runtime::Runtime::new() else {
            return 1;
        };
        let (send, receive) = mpsc::channel();
        let monitor = Monitor::new(if tray_only {
            Duration::from_secs(10)
        } else {
            Duration::ZERO
        });
        let tray = Arc::new(Mutex::new(tray::Shared {
            label: monitor.tray_label(),
            language: locale::resolve(&monitor.prefs.language),
        }));
        runtime.spawn({
            let tray = tray.clone();
            let send = send.clone();
            async move {
                if let Err(error) = tray::run(tray, send).await {
                    eprintln!("MeterNest tray: {error}");
                }
            }
        });
        let mut model = Desktop {
            app: app.clone(),
            panel: None,
            settings: None,
            monitor,
            runtime,
            send,
            tray,
        };
        if !tray_only {
            model.show(View::Panel, None);
        }
        let hold = app.hold();
        let model = Rc::new(RefCell::new(model));
        // The application command handler and GTK timer share the desktop model.
        let timer_model = model.clone();
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let _ = &hold;
            let mut desktop = timer_model.borrow_mut();
            for event in receive.try_iter().take(100) {
                desktop.handle(event);
            }
            desktop.refresh(false);
            glib::ControlFlow::Continue
        });
        ACTIVE.with(|active| active.replace(Some(model)));
        0
    });
    app.run()
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<RefCell<Desktop>>>> = const { RefCell::new(None) };
}

impl Desktop {
    fn window(&self, view: View) -> Option<&Window> {
        match view {
            View::Panel => self.panel.as_ref(),
            View::Settings => self.settings.as_ref(),
        }
    }

    fn window_mut(&mut self, view: View) -> Option<&mut Window> {
        match view {
            View::Panel => self.panel.as_mut(),
            View::Settings => self.settings.as_mut(),
        }
    }

    fn show(&mut self, view: View, anchor: Option<(i32, i32)>) {
        if self.window(view).is_none() {
            match self.create(view) {
                Ok(window) => match view {
                    View::Panel => self.panel = Some(window),
                    View::Settings => self.settings = Some(window),
                },
                Err(error) => {
                    let dialog = gtk::MessageDialog::builder()
                        .modal(true)
                        .message_type(gtk::MessageType::Error)
                        .buttons(gtk::ButtonsType::Close)
                        .text("MeterNest")
                        .secondary_text(error.to_string())
                        .build();
                    dialog.connect_response(|dialog, _| dialog.close());
                    dialog.show();
                    return;
                }
            }
        }
        let Some(window) = self.window(view) else {
            return;
        };
        if matches!(view, View::Panel) {
            window.native.set_decorated(anchor.is_none());
            window.native.set_skip_taskbar_hint(anchor.is_some());
            if let Some((x, y)) = anchor {
                place_under_x11_indicator(&window.native, x, y);
            }
        }
        if !window.present_when_ready {
            window.native.present();
        }
    }

    fn create(&self, view: View) -> wry::Result<Window> {
        let settings = matches!(view, View::Settings);
        let lang = locale::resolve(&self.monitor.prefs.language);
        let native = gtk::ApplicationWindow::new(&self.app);
        native.set_title(&format!(
            "MeterNest · {}",
            locale::text(lang, if settings { "设置" } else { "额度速览" })
        ));
        native.set_resizable(false);
        native.set_icon_name(Some("meternest"));
        native.set_position(gtk::WindowPosition::Center);
        native.set_default_size(
            if settings { 700 } else { 344 },
            if settings { 575 } else { 530 },
        );

        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        native.add(&container);
        native.connect_delete_event(|window, _| {
            window.hide();
            glib::Propagation::Stop
        });
        native.connect_key_press_event({
            let send = self.send.clone();
            move |window, event| {
                if event.keyval() == gdk::keys::constants::Escape && !settings {
                    window.hide();
                    return glib::Propagation::Stop;
                }
                if event.state().contains(gdk::ModifierType::CONTROL_MASK)
                    && event.keyval() == gdk::keys::constants::comma
                {
                    let _ = send.send(Event::Settings);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        });
        if !settings {
            let header = gtk::HeaderBar::new();
            header.set_title(Some("MeterNest"));
            header.set_show_close_button(true);
            let button =
                gtk::Button::from_icon_name(Some("emblem-system-symbolic"), gtk::IconSize::Button);
            button.set_tooltip_text(Some(locale::text(lang, "设置")));
            let send = self.send.clone();
            button.connect_clicked(move |_| {
                let _ = send.send(Event::Settings);
            });
            header.pack_end(&button);
            header.show_all();
            native.set_titlebar(Some(&header));
        }
        container.show();
        let url = format!("{}{}", assets::ORIGIN, view.path());
        let permitted = url.clone();
        let locale = locale::payload(lang);
        let script = format!("window.meterNestLocale = {locale}; window.meterNestWindows = true;");
        let send = self.send.clone();
        let web = WebViewBuilder::new()
            .with_url(&url)
            .with_initialization_script_for_main_only(script, true)
            .with_initialization_script_for_main_only(
                include_str!("../../app/src/desktop/bridge.js"),
                true,
            )
            .with_custom_protocol(assets::SCHEME.into(), |_, request| assets::serve(&request))
            .with_navigation_handler(move |url| url == permitted)
            .with_ipc_handler(move |request| {
                if request.uri() == url.as_str() && request.body().len() <= 16_384 {
                    if let Ok(message) = serde_json::from_str(request.body()) {
                        let _ = send.send(Event::Ipc(view, message));
                    }
                }
            })
            .build_gtk(&container)?;
        if settings {
            // Allocate the WebView before the renderer measures its settings pages.
            native.set_opacity(0.0);
            native.show();
        }
        Ok(Window {
            native,
            web,
            present_when_ready: settings,
        })
    }

    fn refresh(&mut self, force: bool) {
        let codex = self
            .monitor
            .schedule(Source::Codex, force, &self.runtime, &self.send);
        let feed = self
            .monitor
            .schedule(Source::Feed, force, &self.runtime, &self.send);
        if codex || feed {
            self.update();
        }
    }

    fn update(&self) {
        self.tray.lock().unwrap().label = self.monitor.tray_label();
        if let Some(panel) = &self.panel {
            emit(panel, "codex-monitor-updated", &self.monitor.state);
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Result(result) => {
                if self.monitor.complete(result) {
                    self.update();
                }
            }
            Event::Ipc(view, message) => {
                let Some(id) = message["id"].as_u64() else {
                    return;
                };
                let result = self.invoke(
                    view,
                    message["command"].as_str().unwrap_or(""),
                    &message["args"],
                );
                if let Some(window) = self.window(view) {
                    let response = match result {
                        Ok(payload) => json!({"id":id,"ok":true,"payload":payload}),
                        Err(message) => json!({"id":id,"ok":false,"payload":message}),
                    };
                    eval(
                        window,
                        &format!("window.__METER_NEST__.receive({response})"),
                    );
                }
            }
            Event::TogglePanel { x, y } => {
                if let Some(panel) = self
                    .panel
                    .as_ref()
                    .filter(|panel| panel.native.is_visible())
                {
                    panel.native.hide();
                } else {
                    self.show(View::Panel, Some((x, y)));
                }
            }
            Event::ShowPanel => self.show(View::Panel, None),
            Event::Settings => self.show(View::Settings, None),
            Event::Refresh => self.refresh(true),
            Event::Quit => self.app.quit(),
        }
    }

    fn invoke(&mut self, view: View, command: &str, args: &Value) -> Result<Value, &'static str> {
        match (view, command) {
            (View::Settings, "meternest_settings_read") => Ok(self.monitor.prefs.wire()),
            (View::Settings, "meternest_settings_save") => {
                let prefs = Preferences::save(&args["value"], &self.monitor.prefs)?;
                let language = locale::resolve(&prefs.language);
                self.tray.lock().unwrap().language = language;
                if let Some(settings) = &self.settings {
                    settings
                        .native
                        .set_title(&format!("MeterNest · {}", locale::text(language, "设置")));
                }
                self.monitor.apply(prefs);
                if let Some(panel) = &self.panel {
                    emit(panel, "meternest-locale", &locale::payload(language));
                }
                self.update();
                Ok(self.monitor.prefs.wire())
            }
            (View::Settings, "meternest_settings_fit") => {
                if let Some(window) = &self.settings {
                    let height =
                        args["height"].as_f64().unwrap_or(575.0).clamp(460.0, 740.0) as i32;
                    let limit = gdk::Display::default()
                        .and_then(|display| {
                            display.primary_monitor().or_else(|| display.monitor(0))
                        })
                        .map_or(740, |monitor| (monitor.workarea().height() - 72).max(300));
                    window.native.resize(700, height.min(limit));
                }
                Ok(true.into())
            }
            (View::Settings, "meternest_settings_ready") => {
                if let Some(window) = self.settings.as_mut() {
                    window.present_when_ready = false;
                    window.native.set_opacity(1.0);
                    window.native.present();
                }
                Ok(true.into())
            }
            (View::Panel, "codex_monitor_read" | "codex_monitor_select") => {
                Ok(self.monitor.state.clone())
            }
            (View::Panel, "codex_monitor_refresh") => {
                self.refresh(true);
                Ok(self.monitor.state.clone())
            }
            (View::Panel, "codex_monitor_fit") => {
                if let Some(panel) = &self.panel {
                    let height =
                        args["height"].as_f64().unwrap_or(530.0).clamp(240.0, 530.0) as i32;
                    panel.native.resize(344, height);
                }
                Ok(true.into())
            }
            (View::Panel, "codex_monitor_hide") => {
                if let Some(panel) = &self.panel {
                    panel.native.hide();
                }
                Ok(true.into())
            }
            (View::Panel, "codex_monitor_open") => {
                let url = args["url"]
                    .as_str()
                    .and_then(|raw| url::Url::parse(raw).ok())
                    .filter(|url| {
                        url.scheme() == "https"
                            && url.username().is_empty()
                            && url.password().is_none()
                            && matches!(
                                url.host_str(),
                                Some("x.com" | "twitter.com" | "codex-reset.pro")
                            )
                    })
                    .ok_or("链接不可用")?;
                gio::AppInfo::launch_default_for_uri(url.as_str(), gio::AppLaunchContext::NONE)
                    .map_err(|_| "链接不可用")?;
                Ok(true.into())
            }
            _ => Err("操作未完成，请重试"),
        }
    }
}

fn eval(window: &Window, script: &str) {
    let _ = window.web.evaluate_script(script);
}

fn emit(window: &Window, name: &str, payload: &Value) {
    eval(
        window,
        &format!("window.__METER_NEST__?.emit({name:?}, {payload})"),
    );
}

fn place_under_x11_indicator(window: &gtk::ApplicationWindow, x: i32, y: i32) {
    let display = window.display();
    if display.type_().name() != "GdkX11Display" || (x, y) == (0, 0) {
        return;
    }
    if let Some(monitor) = display.monitor_at_point(x, y) {
        let area = monitor.workarea();
        let (width, height) = window.size();
        let width = width.max(344);
        let height = height.max(240);
        let right = (area.x() + area.width() - width).max(area.x());
        let bottom = (area.y() + area.height() - height).max(area.y());
        window.move_(
            (x - width / 2).clamp(area.x(), right),
            (y + 12).clamp(area.y(), bottom),
        );
    }
}
