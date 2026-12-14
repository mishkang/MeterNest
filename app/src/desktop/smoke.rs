// Launch after generating the WebAssembly assets, in a desktop session:
// cargo run --locked -p meternest -- --desktop-smoke
use super::AppHandle;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub fn launch(app: &AppHandle) -> super::Result<()> {
    let mut store = crate::store::Store::in_memory();
    store.set("workBuddyAccounts", serde_json::json!({
        "fixture-one":{"name":"Smoke WorkBuddy One","browser_authorized":true,"balance":{"balance":123}},
        "fixture-two":{"name":"Smoke WorkBuddy Two","browser_authorized":true,"needs_login":true}
    }))?;
    let (mut core, receiver) = crate::build_core(app.clone(), false, store);
    let handle = core.handle.clone();
    app.set_core(handle.clone());
    core.ready = true;
    crate::desktop::install_tray(crate::tray_menu("zh-Hans")?)?;
    std::thread::spawn(move || crate::core::run_loop(core, receiver));
    handle.post_job(Box::new(|core| {
        if !crate::windows::ensure_panel_window(core) {
            core.app.exit(1);
            return;
        }
        crate::windows::ensure_settings_window(core);
        let app = core.app.clone();
        std::thread::spawn(move || run(&app));
    }));
    Ok(())
}

fn run(app: &AppHandle) {
    let result = verify(app, "panel", r#"
        const state = await window.__METER_NEST__.invoke('codex_monitor_read', {});
        return !!state && document.querySelectorAll('[role=tab]').length >= 2
          && getComputedStyle(document.querySelector('body')).marginTop === '0px'
          && getComputedStyle(document.querySelector('body')).borderTopLeftRadius === '14px';
    "#).and_then(|_| verify(app, "settings", r#"
        const state = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        const network = document.querySelector('#tab-network');
        network.click();
        return typeof state.version === 'string' && network.getAttribute('aria-selected') === 'true';
    "#));
    let result = result
        .and_then(|_| verify_settings_reopen(app))
        .and_then(|_| verify_settings_save_bounds(app));
    match result {
        Ok(()) => {
            println!("Native panel and settings assets, IPC and controls passed");
            app.exit(0);
        }
        Err(error) => {
            eprintln!("{error}");
            app.exit(1);
        }
    }
}

fn verify_settings_save_bounds(app: &AppHandle) -> Result<(), String> {
    use tao::platform::macos::WindowExtMacOS;

    let window = app
        .get_webview_window("settings")
        .ok_or("Settings window disappeared")?;
    let bounds = || {
        window
            .on_window(|host| {
                let native = host.window.ns_window().cast::<objc2_app_kit::NSWindow>();
                Ok(unsafe { (&*native).frame() })
            })
            .map_err(|error| error.message)
    };
    std::thread::sleep(Duration::from_millis(150));
    let initial = bounds()?;
    verify(
        app,
        "settings",
        r#"
        document.querySelector('#tab-codex-accounts').click();
        document.querySelector('#accounts-workbuddy').click();
        return document.querySelector('#codex-automation-settings').hidden
          && document.querySelector('#tab-automation') === null
          && !document.querySelector('#accounts-workbuddy-panel').hidden
          && document.querySelector('#accounts-codex-panel').hidden;
    "#,
    )?;
    verify(app, "settings", r#"
        const rows = document.querySelector('#saved-workbuddy-accounts');
        const end = Date.now() + 4000;
        while (!rows.textContent.includes('Smoke WorkBuddy One') && Date.now() < end) {
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        const row = [...rows.children].find(row => row.textContent.includes('Smoke WorkBuddy One'));
        if (!row || !row.textContent.includes('123')) throw Error('Account balance missing');
        if (rows.textContent.includes('速览使用')) throw Error('Unexpected overview account badge');
        const menu = document.querySelector('#workbuddy-account-menu');
        const labels = () => [...menu.children].map(item => item.textContent).join('/');
        const expired = [...rows.children].find(row => row.textContent.includes('Smoke WorkBuddy Two'));
        expired.querySelector('.account-more').click();
        if (labels() !== '重新登录/自动任务/移除账号') throw Error('Expired WorkBuddy account menu: ' + labels());
        row.querySelector('.account-more').click();
        if (labels() !== '切换账号/自动任务/移除账号') throw Error('WorkBuddy account menu: ' + labels());
        const item = [...menu.children].find(item => item.textContent === '自动任务');
        item.click();
        if (document.querySelector('#workbuddy-task-settings').hidden) throw Error('WorkBuddy task panel did not open');
        document.querySelector('#workbuddy-account-daily').click();
        await new Promise(resolve => setTimeout(resolve, 150));
        const state = await window.__METER_NEST__.invoke('meternest_workbuddy_accounts',{action:'list'});
        if (!state.accounts.find(row=>row.id==='fixture-one').daily || state.accounts.find(row=>row.id==='fixture-two').daily) {
            throw Error('Per-account WorkBuddy preferences were not isolated');
        }
        document.querySelector('#back-from-workbuddy-task').click();
        return !document.querySelector('#accounts-workbuddy-panel').hidden;
    "#)?;
    for page in ["general", "network", "codex-accounts", "about"] {
        verify(app, "settings", &format!(
            "document.querySelector('#tab-{page}').click(); return !document.querySelector('#{page}-settings').hidden;"
        ))?;
        if bounds()? != initial {
            return Err(format!("Settings frame changed switching to {page}"));
        }
    }
    verify(app, "settings", r#"
        if (document.querySelector('#save')) throw Error('Legacy save button is still present');
        document.querySelector('#tab-general').click();
        document.querySelector('#tray-value').click();
        await new Promise(resolve => setTimeout(resolve, 100));
        const prefs = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        if (!prefs.showTrayValue) throw Error('Switch did not save automatically');
        return true;
    "#)?;
    verify(app, "settings", r#"
        document.querySelector('#tab-network').click();
        const interval = document.querySelector('#refresh-codex');
        interval.focus();
        interval.value = '2';
        interval.dispatchEvent(new Event('input', {bubbles:true}));
        interval.blur();
        await new Promise(resolve => setTimeout(resolve, 100));
        const prefs = await window.__METER_NEST__.invoke('meternest_settings_read', {});
        if (prefs.refreshMinutes.codex !== 2) throw Error('Interval did not save on blur');
        return true;
    "#)?;
    verify(app, "settings", r#"
        const interval = document.querySelector('#refresh-codex');
        interval.focus();
        interval.value = '0';
        interval.dispatchEvent(new Event('input', {bubbles:true}));
        interval.blur();
        if (!document.querySelector('#settings-message').open) throw Error('Validation message did not open');
        document.querySelector('#dismiss-settings-message').click();
        return interval.value === '0';
    "#)?;
    let after = bounds()?;
    if after != initial {
        return Err(format!("Settings frame changed while saving: {initial:?} to {after:?}"));
    }
    Ok(())
}

fn verify_settings_reopen(app: &AppHandle) -> Result<(), String> {
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use tao::platform::macos::WindowExtMacOS;

    let dock_policy = || app.on_ui(|_| {
        let main = objc2_foundation::MainThreadMarker::new().unwrap();
        Ok(NSApplication::sharedApplication(main).activationPolicy())
    }).map_err(|error| error.message);

    let window = app
        .get_webview_window("settings")
        .ok_or("Settings window disappeared")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !window.is_visible().unwrap_or(false) {
        if Instant::now() >= deadline {
            return Err("Initial settings window was not shown".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if dock_policy()? != NSApplicationActivationPolicy::Regular {
        return Err("Opening settings did not show the Dock icon".into());
    }
    let moved = window
        .on_window(|host| {
            let native = host.window.ns_window().cast::<objc2_app_kit::NSWindow>();
            let native = unsafe { &*native };
            let screen = native
                .screen()
                .ok_or_else(|| super::failed("Missing settings screen"))?;
            let area = screen.visibleFrame();
            let mut frame = native.frame();
            let center_dx = frame.origin.x + frame.size.width / 2.0 - area.origin.x - area.size.width / 2.0;
            let center_dy = frame.origin.y + frame.size.height / 2.0 - area.origin.y - area.size.height / 2.0;
            if center_dx.abs() > 1.0 || center_dy.abs() > 1.0 {
                return Err(super::failed(format!("Settings first opened off center: {frame:?} within {area:?}")));
            }
            let left = area.origin.x + 8.0;
            let right = area.origin.x + area.size.width - frame.size.width - 8.0;
            frame.origin.x = if (frame.origin.x - left).abs() > 10.0 {
                left
            } else {
                right.max(left)
            };
            native.setFrame_display(frame, true);
            Ok(native.frame())
        })
        .map_err(|error| error.message)?;
    verify(app, "settings", r#"
        document.querySelector('#tab-network').click();
        const interval = document.querySelector('#refresh-codex');
        interval.focus();
        interval.value = '3';
        interval.dispatchEvent(new Event('input', {bubbles:true}));
        return true;
    "#)?;
    window.on_window(|host| {
        let native = host.window.ns_window().cast::<objc2_app_kit::NSWindow>();
        unsafe { (&*native).performClose(None) };
        Ok(())
    }).map_err(|error| error.message)?;
    let closing = Instant::now() + Duration::from_secs(5);
    while app.get_webview_window("settings").is_some() {
        if Instant::now() >= closing {
            return Err("Settings did not close after saving the active input".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if dock_policy()? != NSApplicationActivationPolicy::Accessory {
        return Err("Closing settings did not hide the Dock icon".into());
    }
    let core = app.core().ok_or("Missing core")?;
    core.post_job(Box::new(crate::windows::ensure_settings_window));

    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Some(reopened) = app.get_webview_window("settings") {
            if reopened.is_visible().unwrap_or(false) {
                if dock_policy()? != NSApplicationActivationPolicy::Regular {
                    return Err("Reopening settings did not restore the Dock icon".into());
                }
                let frame = reopened
                    .on_window(|host| {
                        let native = host.window.ns_window().cast::<objc2_app_kit::NSWindow>();
                        Ok(unsafe { (&*native).frame() })
                    })
                    .map_err(|error| error.message)?;
                if frame != moved {
                    return Err(format!(
                        "Settings reopened at {frame:?} after moving to {moved:?}"
                    ));
                }
                return verify(
                    app,
                    "settings",
                    r#"
                        const prefs = await window.__METER_NEST__.invoke('meternest_settings_read', {});
                        return prefs.refreshMinutes.codex === 3
                            && document.querySelector('#version').textContent.includes('MeterNest');
                    "#,
                );
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("Settings did not become visible after reopening".into())
}

fn verify(app: &AppHandle, label: &str, code: &str) -> Result<(), String> {
    let window = app
        .get_webview_window(label)
        .ok_or_else(|| format!("{label}: missing window"))?;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let key = format!("__smoke_{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let script = format!(
        r#"
        if (!window.{key}) {{
            window.{key} = 'pending';
            (async () => {{ {code} }})().then(ok => {{
                window.{key} = ok ? 'passed' : 'not ready';
            }}, error => {{ window.{key} = 'error: ' + String(error); }});
        }}
        window.{key};
    "#
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut last = String::new();
    while Instant::now() < deadline {
        let (tx, rx) = mpsc::channel();
        window
            .on_window({
                let script = script.clone();
                move |host| {
                    host.webview
                        .evaluate_script_with_callback(&script, move |value| {
                            let _ = tx.send(value);
                        })
                        .map_err(super::failed)
                }
            })
            .map_err(|err| err.message)?;
        last = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        let result = last.trim_matches('"');
        if result == "passed" {
            return Ok(());
        }
        if result.starts_with("error: ") {
            return Err(format!("{label}: {result}"));
        }
        if result == "not ready" {
            let _ = window.eval(format!("delete window.{key}"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("{label}: native WebView test timed out ({last})"))
}
