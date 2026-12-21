mod assets;
mod instance;
#[cfg(debug_assertions)]
pub mod smoke;

use crate::core::CoreHandle;
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, OnceLock};
use std::time::Duration;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Window, WindowBuilder};
use tray_icon::{Icon, TrayIcon, TrayIconEvent};
use wry::{WebView, WebViewBuilder};

pub use tao::dpi::LogicalPosition;
pub use tao::dpi::{LogicalSize, Position, Size};
pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum View {
    Panel,
    Settings,
    Hover,
}
impl View {
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "panel" => Some(Self::Panel),
            "settings" => Some(Self::Settings),
            "hover" => Some(Self::Hover),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::Settings => "settings",
            Self::Hover => "hover",
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::Panel => "/codex-monitor/panel.html",
            Self::Settings => "/settings/index.html",
            Self::Hover => "/codex-monitor/hover.html",
        }
    }
}

struct HostedWindow {
    webview: WebView,
    window: Window,
    generation: u64,
}

#[derive(Default)]
struct Ui {
    windows: HashMap<View, HostedWindow>,
    tray: Option<TrayIcon>,
    application_menu: Option<muda::Menu>,
    settings_position: Option<objc2_foundation::NSRect>,
}

impl Ui {
    fn close_window(&mut self, view: View) {
        let Some(host) = self.windows.remove(&view) else { return };
        if view == View::Settings {
            use tao::platform::macos::WindowExtMacOS;
            let native = host.window.ns_window().cast::<objc2_app_kit::NSWindow>();
            self.settings_position = unsafe { native.as_ref() }.map(|window| window.frame());
        }
        drop(host);
        if view == View::Settings {
            show_settings_dock_icon(false);
        }
    }
}

fn show_settings_dock_icon(visible: bool) {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    if let Some(main) = objc2_foundation::MainThreadMarker::new() {
        let policy = if visible { NSApplicationActivationPolicy::Regular }
            else { NSApplicationActivationPolicy::Accessory };
        let app = NSApplication::sharedApplication(main);
        if app.activationPolicy() != policy {
            let _ = app.setActivationPolicy(policy);
        }
    }
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

type MainJob = dyn FnOnce(&EventLoopWindowTarget<Message>) + Send;

enum Message {
    Main(Box<MainJob>),
    Menu(muda::MenuEvent),
    Tray(TrayIconEvent),
    Relaunch,
    Quit(i32),
    Exit(i32),
}

struct AppState {
    proxy: EventLoopProxy<Message>,
    runtime: tokio::runtime::Handle,
    app_thread: std::thread::ThreadId,
    core: OnceLock<CoreHandle>,
}

#[derive(Clone)]
pub struct AppHandle(Arc<AppState>);

impl AppHandle {
    fn signal(&self, event: Message) -> Result<()> {
        self.0
            .proxy
            .send_event(event)
            .map_err(|_| AppError::message("应用已退出"))
    }

    pub fn core(&self) -> Option<&CoreHandle> {
        self.0.core.get()
    }
    pub fn set_core(&self, handle: CoreHandle) {
        let _ = self.0.core.set(handle);
    }
    pub fn runtime(&self) -> &tokio::runtime::Handle {
        &self.0.runtime
    }

    pub fn run_on_main_thread(&self, f: impl FnOnce() + Send + 'static) -> Result<()> {
        self.signal(Message::Main(Box::new(move |_| f())))
    }

    fn on_ui<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Ui) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        if std::thread::current().id() == self.0.app_thread {
            return UI.with_borrow_mut(f);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.run_on_main_thread(move || {
            let value = UI.with_borrow_mut(f);
            let _ = tx.send(value);
        })?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| AppError::message("桌面窗口未响应"))?
    }

    pub fn get_webview_window(&self, label: &str) -> Option<WebviewWindow> {
        let view = View::from_label(label)?;
        let generation = self
            .on_ui(move |ui| Ok(ui.windows.get(&view).map(|w| w.generation)))
            .ok()??;
        Some(WebviewWindow {
            app: self.clone(),
            view,
            generation,
        })
    }

    pub fn create_window(
        &self,
        view: View,
        title: String,
        initial_script: String,
        width: f64,
        height: f64,
    ) -> Result<WebviewWindow> {
        let (tx, rx) = mpsc::sync_channel(1);
        let app = self.clone();
        self.signal(Message::Main(Box::new(move |target| {
            let result = create_window(
                target,
                app,
                view,
                title,
                initial_script,
                LogicalSize::new(width, height),
            );
            let _ = tx.send(result);
        })))?;
        rx.recv().map_err(|_| AppError::message("窗口创建失败"))?
    }

    pub fn tray(&self) -> Option<Tray> {
        self.on_ui(|ui| Ok(ui.tray.is_some()))
            .ok()?
            .then(|| Tray(self.clone()))
    }

    pub fn exit(&self, code: i32) {
        let _ = self.signal(Message::Quit(code));
    }
}

#[derive(Clone)]
pub struct WebviewWindow {
    app: AppHandle,
    view: View,
    generation: u64,
}
impl WebviewWindow {
    pub fn label(&self) -> &'static str {
        self.view.label()
    }
    pub fn app_handle(&self) -> &AppHandle {
        &self.app
    }
    fn on_window<T: Send + 'static>(
        &self,
        f: impl FnOnce(&HostedWindow) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (view, generation) = (self.view, self.generation);
        self.app.on_ui(move |ui| {
            f(ui.windows
                .get(&view)
                .filter(|w| w.generation == generation)
                .ok_or_else(|| AppError::message("窗口已关闭"))?)
        })
    }
    pub fn eval(&self, script: String) -> Result<()> {
        self.on_window(move |window| window.webview.evaluate_script(&script).map_err(failed))
    }
    pub fn emit(&self, event: &str, payload: impl Serialize) -> Result<()> {
        let args = serde_json::to_string(&(event, payload)).map_err(failed)?;
        self.eval(format!("window.__METER_NEST__.emit(...{args})"))
    }
    pub fn is_visible(&self) -> Result<bool> {
        self.on_window(|w| Ok(w.window.is_visible()))
    }

    pub fn has_saved_settings_position(&self) -> Result<bool> {
        self.app.on_ui(|ui| Ok(ui.settings_position.is_some()))
    }

    pub fn reveal_settings(&self) -> Result<()> {
        self.on_window(|w| {
            if !w.window.is_visible() {
                show_settings_dock_icon(true);
                w.window.set_visible(true);
                w.window.set_focus();
            }
            Ok(())
        })
    }

    pub fn set_focus(&self) -> Result<()> {
        self.on_window(|w| {
            w.window.set_focus();
            Ok(())
        })
    }
    pub fn unminimize(&self) -> Result<()> {
        self.on_window(|w| {
            w.window.set_minimized(false);
            Ok(())
        })
    }
    pub fn is_focused(&self) -> Result<bool> {
        self.on_window(|w| Ok(w.window.is_focused()))
    }
    pub fn set_title(&self, title: impl Into<String>) -> Result<()> {
        let title = title.into();
        self.on_window(move |w| {
            w.window.set_title(&title);
            Ok(())
        })
    }
    pub fn set_size(&self, size: impl Into<Size>) -> Result<()> {
        let size = size.into();
        self.on_window(move |w| {
            w.window.set_inner_size(size);
            Ok(())
        })
    }
    pub fn set_position(&self, position: impl Into<Position>) -> Result<()> {
        let position = position.into();
        self.on_window(move |w| {
            w.window.set_outer_position(position);
            Ok(())
        })
    }

    pub fn destroy(&self) -> Result<bool> {
        let (view, generation) = (self.view, self.generation);
        self.app.on_ui(move |ui| {
            let current = ui.windows.get(&view).is_some_and(|window| window.generation == generation);
            if current {
                ui.close_window(view);
            }
            Ok(current)
        })
    }
    pub fn with_native_view(
        &self,
        f: impl FnOnce(*mut std::ffi::c_void, *mut std::ffi::c_void) + Send + 'static,
    ) -> Result<()> {
        use tao::platform::macos::WindowExtMacOS;
        use wry::WebViewExtMacOS;
        self.on_window(move |w| {
            let view = w.webview.webview();
            f(
                w.window.ns_window(),
                objc2::rc::Retained::as_ptr(&view).cast_mut().cast(),
            );
            Ok(())
        })
    }
    pub fn set_ignore_cursor_events(&self, ignore: bool) -> Result<()> {
        self.on_window(move |w| w.window.set_ignore_cursor_events(ignore).map_err(failed))
    }
}

pub struct Tray(AppHandle);
impl Tray {
    pub fn set_language(&self, language: &'static str) -> Result<()> {
        self.0.on_ui(move |ui| {
            if let Some(tray) = &ui.tray {
                tray.set_menu(Some(Box::new(crate::tray_menu(language)?)));
            }
            Ok(())
        })
    }

}

pub fn app_icon() -> Result<Icon> {
    let mut decoder = png::Decoder::new(&include_bytes!("../../icons/icon.png")[..]);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(failed)?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).map_err(failed)?;
    pixels.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return Err(AppError::message("MeterNest 图标格式无效")),
    };
    Icon::from_rgba(rgba, info.width, info.height).map_err(failed)
}
fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::message(error.to_string())
}

#[derive(Deserialize)]
struct Request {
    id: u32,
    command: String,
    args: Value,
}

fn create_window(
    target: &EventLoopWindowTarget<Message>,
    app: AppHandle,
    view: View,
    title: String,
    initial_script: String,
    size: LogicalSize<f64>,
) -> Result<WebviewWindow> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let generation = NEXT.fetch_add(1, Ordering::Relaxed);
    let settings = view == View::Settings;
    let mut window_builder = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(size)
        .with_visible(false)
        .with_resizable(false)
        .with_decorations(settings)
        .with_minimizable(settings)
        .with_maximizable(false)
        .with_transparent(!settings)
        .with_focused(false)
        .with_focusable(matches!(view, View::Panel | View::Settings));
    if settings {
        use tao::platform::macos::WindowBuilderExtMacOS;
        window_builder = window_builder
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_titlebar_transparent(true);
    }
    let window = window_builder.build(target).map_err(failed)?;
    {
        use tao::platform::macos::WindowExtMacOS;
        let owner = window.ns_window().cast::<objc2_app_kit::NSWindow>();
        if let Some(owner) = unsafe { owner.as_ref() } {
            if settings {
                if let Some(frame) = UI.with_borrow(|ui| ui.settings_position) {
                    owner.setFrame_display(frame, false);
                }
            } else {
                owner.setHasShadow(false);
            }
        }
    }
    let access = WebviewWindow {
        app: app.clone(),
        view,
        generation,
    };
    let ipc_window = access.clone();
    let permits = Arc::new(tokio::sync::Semaphore::new(16));
    let path = format!("{}{}", assets::ORIGIN, view.path());
    let nav = path.clone();
    let handler_path = path.clone();
    let load_info = access.clone();
    let webview = WebViewBuilder::new()
        .with_transparent(!settings)
        .with_accept_first_mouse(view == View::Panel)
        .with_initialization_script_for_main_only(initial_script, true)
        .with_initialization_script_for_main_only(include_str!("bridge.js"), true)
        .with_custom_protocol(assets::SCHEME.to_owned(), |_, request| {
            assets::serve(&request)
        })
        .with_navigation_handler(move |url| url == nav)
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            if request.uri().to_string() != handler_path || request.body().len() > 65536 {
                return;
            }
            let Ok(request) = serde_json::from_str::<Request>(request.body()) else {
                return;
            };
            if request.command == "meternest_settings_drag" && settings {
                let result = ipc_window.on_window(|hosted| hosted.window.drag_window().map_err(failed));
                respond(&ipc_window, request.id, result.map(|()| Value::Null));
                return;
            }
            let reply = ipc_window.clone();
            if matches!(request.command.as_str(),
                "meternest_client_proxy" | "meternest_settings_read" | "meternest_settings_save" |
                "meternest_account_automation" | "meternest_workbuddy_accounts" | "meternest_settings_close")
            {
                crate::bridge::queue_settings_request(
                    ipc_window.clone(), request.command, request.args,
                    move |result| respond(&reply, request.id, result),
                );
                return;
            }
            let Ok(permit) = permits.clone().try_acquire_owned() else {
                let id = request.id;
                let app = reply.app.clone();
                let _ = app.run_on_main_thread(move || {
                    respond(&reply, id, Err(AppError::message("操作进行中，请稍候")))
                });
                return;
            };
            ipc_window.app.runtime().spawn_blocking(move || {
                let _permit = permit;
                let id = request.id;
                let result = crate::bridge::dispatch(reply.clone(), &request.command, request.args);
                respond(&reply, id, result);
            });
        })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, wry::PageLoadEvent::Finished) && url == path {
                crate::windows::loaded(&load_info);
            }
        })
        .with_url(format!("{}{}", assets::ORIGIN, view.path()))
        .build(&window)
        .map_err(failed)?;
    UI.with_borrow_mut(|ui| {
        ui.windows.insert(
            view,
            HostedWindow {
                webview,
                window,
                generation,
            },
        );
    });
    Ok(access)
}

fn respond(window: &WebviewWindow, id: u32, result: Result<Value>) {
    let frame = match result {
        Ok(payload) => json!({"id":id,"ok":true,"payload":payload}),
        Err(error) => json!({"id":id,"ok":false,"payload":error.message}),
    };
    let _ = window.eval(format!("window.__METER_NEST__.receive({frame})"));
}

pub fn run(start: impl FnOnce(&AppHandle) -> Result<()> + 'static, tray_only: bool) -> Result<()> {
    let listener = match instance::open(tray_only)? {
        Some(listener) => listener,
        None => return Ok(()),
    };
    let mut event_loop = EventLoopBuilder::<Message>::with_user_event().build();
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let proxy = event_loop.create_proxy();
    let app = AppHandle(Arc::new(AppState {
        proxy: proxy.clone(),
        runtime: runtime.handle().clone(),
        app_thread: std::thread::current().id(),
        core: OnceLock::new(),
    }));
    listener.listen({
        let proxy = proxy.clone();
        move || {
            let _ = proxy.send_event(Message::Relaunch);
        }
    });
    let handle = proxy.clone();
    muda::MenuEvent::set_event_handler(Some(move |event| {
        let _ = handle.send_event(Message::Menu(event));
    }));
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = proxy.send_event(Message::Tray(event));
    }));
    let mut start = Some(start);
    let mut quitting = false;

    event_loop.run(move |event, target, control| {
        let _ = (&runtime, &listener);
        *control = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                if let Some(start) = start.take() {
                    if let Err(error) = start(&app) {
                        crate::startup_failure_dialog(&error);
                        *control = ControlFlow::ExitWithCode(1);
                    }
                }
            }
            Event::UserEvent(Message::Main(job)) => job(target),
            Event::UserEvent(Message::Relaunch) => {
                if let Some(core) = app.core() {
                    core.post_job(Box::new(crate::monitor::toggle));
                }
            }
            Event::UserEvent(Message::Tray(event)) => crate::handle_tray_event(&app, event),
            Event::UserEvent(Message::Menu(event)) => {
                crate::handle_tray_action(&app, event.id().as_ref())
            }
            Event::UserEvent(Message::Quit(code)) if !quitting => {
                quitting = true;
                let handle = app.clone();
                if let Some(core) = app.core() {
                    core.post_job(Box::new(move |core| {
                        {
                            crate::automations::system_wake::dispose(core);
                            crate::automations::scheduler::dispose(core);
                        }
                        crate::monitor::dispose(core);
                        let _ = handle.signal(Message::Exit(code));
                    }));
                } else {
                    *control = ControlFlow::ExitWithCode(code);
                }
            }
            Event::UserEvent(Message::Exit(code)) => *control = ControlFlow::ExitWithCode(code),
            Event::WindowEvent {
                window_id, event, ..
            } => {
                let view = UI.with_borrow(|ui| {
                    ui.windows
                        .iter()
                        .find(|(_, w)| w.window.id() == window_id)
                        .map(|(view, _)| *view)
                });
                if let Some(view) = view {
                    match event {
                        WindowEvent::CloseRequested => {
                            if view == View::Panel {
                                if let Some(core) = app.core() {
                                    core.post_job(Box::new(crate::monitor::hide_panel));
                                }
                            } else if view == View::Settings {
                                if let Some(window) = app.get_webview_window("settings") {
                                    // Flush the active field before destroying its WebView.
                                    let _ = window.eval(
                                        "if (!window.__METER_NEST__.emit('meternest-settings-closing')) window.__METER_NEST__.invoke('meternest_settings_close', {});".into(),
                                    );
                                }
                            } else {
                                UI.with_borrow_mut(|ui| ui.close_window(view));
                            }
                        }
                        WindowEvent::Focused(focused) => {
                            crate::windows::focused(&app, view, focused)
                        }
                        _ => {}
                    }
                }
            }
            Event::LoopDestroyed => UI.with_borrow_mut(|ui| {
                ui.windows.clear();
                ui.tray.take();
            }),
            _ => {}
        }
    });
}

pub fn install_tray(menu: muda::Menu) -> Result<()> {
    let tray = tray_icon::TrayIconBuilder::new()
        .with_icon(app_icon()?)
        .with_icon_as_template(cfg!(target_os = "macos"))
        .with_menu_on_left_click(false)
        .with_menu(Box::new(menu))
        .build()
        .map_err(failed)?;
    UI.with_borrow_mut(|ui| ui.tray = Some(tray));
    Ok(())
}

pub fn install_application_menu(menu: muda::Menu) {
    menu.init_for_nsapp();
    UI.with_borrow_mut(|ui| ui.application_menu = Some(menu));
}
