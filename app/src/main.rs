#[cfg(not(target_os = "macos"))]
compile_error!("MeterNest supports macOS only");

mod automations;
mod bridge;
mod client_proxy;
mod codex_accounts;
mod constants;
mod core;
mod error;
mod i18n;
mod login_startup;
mod macos;
mod monitor;
mod paths;
mod prefs;
mod store;
mod util;
mod vault;
mod windows;
mod workbuddy;

mod desktop;

use crate::core::{Core, CoreHandle, SettingsState};
use crate::desktop::{AppHandle, Result};
use muda::Submenu;
use muda::{Menu, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    #[cfg(debug_assertions)]
    if argv.iter().any(|arg| arg == "--layout-probe") {
        if let Err(error) = desktop::run(desktop::smoke::layout_probe, true) {
            eprintln!("probe: {error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(debug_assertions)]
    if argv.iter().any(|arg| arg == "--desktop-smoke") {
        if let Err(error) = desktop::run(desktop::smoke::launch, true) {
            startup_failure_dialog(&error);
            std::process::exit(1);
        }
        return;
    }
    let tray_only = argv.iter().any(|arg| arg == login_startup::TRAY_ONLY_ARG);
    if let Err(error) = desktop::run(move |app| launch(app, argv, tray_only), tray_only) {
        startup_failure_dialog(&error);
        std::process::exit(1);
    }
}

fn launch(app: &AppHandle, argv: Vec<String>, tray_only: bool) -> Result<()> {
    let store = match store::Store::open() {
        Ok(store) => store,
        Err(error) => {
            config_failure_dialog(&error);
            app.exit(1);
            return Ok(());
        }
    };
    vault::migrate(&store);
    desktop::install_application_menu(application_menu()?);
    let (core, receiver) = build_core(app.clone(), util::is_packaged(), store);
    let handle = core.handle.clone();
    app.set_core(handle.clone());
    let login = login_startup::LoginStartup::new(util::is_packaged());
    let at_login = tray_only || login.was_opened_at_login(&argv);
    if let Err(error) = desktop::install_tray(tray_menu(i18n::resolve(&core.prefs()))?) {
        eprintln!("MeterNest: {error}");
    }
    {
        if core.packaged {
            macos::notifications::install(handle.clone());
        }
        if let Some(mtm) = objc2_foundation::MainThreadMarker::new() {
            macos::power::install_workspace_monitors(handle.clone(), mtm);
            let icons = [1, 2, 3].map(|scale| (scale, monitor::tray_icon::rasterize(scale)));
            macos::apply_tray_icon(&icons, mtm);
        }
    }
    std::thread::spawn(move || core::run_loop(core, receiver));
    handle.post_job(Box::new(move |core| {
        let ready = monitor::start(core, at_login);
        core.ready = ready;
        client_proxy::startup(core);
        if ready {
            {
                automations::scheduler::start(core);
                automations::system_wake::sync(core);
            }
            if core.prefs()["openAtLogin"] == true {
                core.handle.spawn_task(async move {
                    let _ = tokio::task::spawn_blocking(|| {
                        login_startup::LoginStartup::new(true).reconcile()
                    })
                    .await;
                });
            }
        } else if failure_dialog(i18n::resolve(&core.prefs())) == 0 {
            core.settings.selected_page = "general".into();
            windows::ensure_settings_window(core);
        } else {
            core.app.exit(0);
        }
    }));
    Ok(())
}

fn startup_failure_dialog(error: &error::AppError) {
    eprintln!("MeterNest: {error}");
}

fn build_item(id: &str, label: &str) -> MenuItem {
    MenuItem::with_id(id, label, true, None)
}

fn application_menu() -> Result<Menu> {
    let about = build_item("tray-about", "关于 MeterNest");
    let settings = MenuItem::with_id("tray-settings", "设置…", true, "Cmd+Comma".parse().ok());
    let quit = MenuItem::with_id("tray-quit", "退出 MeterNest", true, "Cmd+Q".parse().ok());
    let app = Submenu::with_items(
        "MeterNest",
        true,
        &[&about, &settings, &PredefinedMenuItem::separator(), &quit],
    )
    .map_err(menu_error)?;
    let edit = Submenu::with_items(
        "编辑",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )
    .map_err(menu_error)?;
    Menu::with_items(&[&app, &edit]).map_err(menu_error)
}

fn menu_error(error: impl std::fmt::Display) -> error::AppError {
    error::AppError::message(error.to_string())
}

fn tray_menu(language: &str) -> Result<Menu> {
    let accounts = build_item("tray-accounts", i18n::text(language, "账号管理"));
    let settings = build_item("tray-settings", i18n::text(language, "设置"));
    let about = build_item("tray-about", i18n::text(language, "关于"));
    let quit = MenuItem::with_id(
        "tray-quit",
        i18n::text(language, "退出"),
        true,
        "Cmd+Q".parse().ok(),
    );
    Menu::with_items(&[
        &accounts,
        &settings,
        &about,
        &PredefinedMenuItem::separator(),
        &quit,
    ])
    .map_err(menu_error)
}

fn set_tray_menu(app: &AppHandle, language: &'static str) -> Result<()> {
    match app.tray() {
        Some(tray) => tray.set_language(language),
        None => Ok(()),
    }
}

fn handle_tray_event(app: &AppHandle, event: TrayIconEvent) {
    let Some(state) = app.core() else {
        return;
    };
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Down,
            ..
        } => state.post_job(Box::new(monitor::on_tray_left_press)),
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => state.post_job(Box::new(monitor::on_tray_left_release)),
        TrayIconEvent::Click {
            button: MouseButton::Right,
            button_state: MouseButtonState::Down,
            ..
        } => state.post_job(Box::new(|core| {
            monitor::hover::hide(core);
            monitor::hide_panel(core);
        })),
        TrayIconEvent::Enter { .. } => state.post_job(Box::new(monitor::hover::enter)),
        TrayIconEvent::Leave { .. } => state.post_job(Box::new(monitor::hover::hide)),
        _ => {}
    }
}
fn handle_tray_action(app: &AppHandle, id: &str) {
    let Some(state) = app.core() else {
        return;
    };
    match id {
        "tray-quit" => app.exit(0),
        "tray-accounts" | "tray-settings" | "tray-about" => {
            let page = match id {
                "tray-accounts" => "codex-accounts",
                "tray-about" => "about",
                _ => "general",
            };
            state.post_job(Box::new(move |core| {
                core.settings.selected_page = page.into();
                windows::ensure_settings_window(core);
            }));
        }
        _ => {}
    }
}

fn build_core(
    app: AppHandle,
    packaged: bool,
    store: store::Store,
) -> (Core, std::sync::mpsc::Receiver<core::Job>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = CoreHandle {
        tx,
        runtime: app.runtime().clone(),
    };
    let preferences = store.get("preferences");
    let monitor = monitor::Monitor::new(
        &preferences,
        store.get("resetNotificationHistory"),
        store.get("resetFeedCache"),
    );
    let scheduler =
        automations::scheduler::Scheduler::new(preferences, store.get("automationHistory"));
    let wake = automations::system_wake::SystemWake::new(packaged);
    let core = Core {
        app,
        handle,
        store,
        monitor,
        scheduler,
        wake,
        settings: SettingsState {
            selected_page: "general".into(),
            created: false,
            loaded: false,
            pending_navigate: None,
        },
        ready: false,
        client_proxy: Default::default(),
        codex_switching: false,
        workbuddy_accounts: Default::default(),
        codex_login_cancel: None,
        packaged,
    };
    (core, rx)
}

fn config_failure_dialog(error: &error::AppError) {
    let script = r#"on run argv
        display dialog (item 1 of argv) with title "MeterNest" buttons {"退出 MeterNest"} default button 1 with icon stop
    end run"#;
    let message = format!("无法读取或备份 MeterNest 的配置文件。请检查用户资料库中 Application Support/MeterNest 的权限后重试。\n\n{}", error);
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", script, "--", &message])
        .output();
}

/// Allow opening settings when the menu bar icon could not be created.
fn failure_dialog(_language: &str) -> i32 {
    let script = r#"display dialog "无法创建菜单栏图标。请检查菜单栏是否可用，然后重新启动 MeterNest。也可以先打开设置检查配置。" with title "MeterNest" buttons {"打开设置", "退出 MeterNest"} default button 1 cancel button 2 with icon stop"#;
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .output();
    match output {
        Ok(result) => {
            if result.status.success() {
                0
            } else {
                1
            }
        }
        Err(_) => 1,
    }
}
