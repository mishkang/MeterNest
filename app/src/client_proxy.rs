use crate::{core::Core, error::AppError, util::now_ms};
use objc2::rc::Retained;
use objc2_app_kit::{NSRunningApplication as App, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const ID: &str = "com.openai.codex";
const PATH: &str = "/Applications/ChatGPT.app";
const KEYS: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

#[derive(Default)]
pub struct State {
    pub busy: bool,
    switch_done: Option<SwitchDone>,
    panel_launch: bool,
    generation: u64,
    plain_launch: bool,
    port: Option<bool>,
    work_test: u64,
    work_port: Option<(String, bool)>,
    work_testing: bool,
    message: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Config {
    enabled: bool,
    follow: bool,
    proxy: String,
    bypass: String,
}
fn config(c: &Core) -> Config {
    stored_config(c, "clientProxy")
}
fn stored_config(c: &Core, key: &str) -> Config {
    serde_json::from_value(c.store.get(key)).unwrap_or_else(|_| Config {
        enabled: false,
        follow: true,
        proxy: "http://127.0.0.1:7899".into(),
        bypass: "localhost,127.0.0.1,::1".into(),
    })
}
fn valid(p: &str) -> bool {
    p.starts_with("http://")
        && p.len() <= 2048
        && url::Url::parse(p).is_ok_and(|u| {
            u.scheme() == "http"
                && u.host().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.path() == "/"
                && u.query().is_none()
                && u.fragment().is_none()
                && u.port() != Some(0)
        })
        && !p.contains(['@', ';', ' ', '\n', '\t', '\r', '\\'])
}
impl Config {
    fn effective(mut self, c: &Core) -> Self {
        if self.follow {
            self.proxy = c.proxy_url()
        }
        self.resolve()
    }
    fn resolve(mut self) -> Self {
        self.proxy = self.proxy.trim().to_owned();
        self.enabled = self.enabled && valid(&self.proxy);
        self
    }
    fn args(&self) -> [String; 2] {
        let list = self
            .bypass
            .split(',')
            .map(|s| if s == "::1" { "[::1]" } else { s })
            .collect::<Vec<_>>()
            .join(";");
        [
            format!("--proxy-server={}", self.proxy),
            format!("--proxy-bypass-list={list}"),
        ]
    }
    fn env(&self, i: usize) -> &str {
        if i < 6 {
            &self.proxy
        } else {
            &self.bypass
        }
    }
}
fn current() -> Result<Option<Retained<App>>, ()> {
    let apps = App::runningApplicationsWithBundleIdentifier(&NSString::from_str(ID));
    // AppKit may still list a closed client.
    let mut live = apps.iter().filter(|app| {
        let pid = app.processIdentifier();
        !app.isTerminated() && (pid <= 0 || unsafe { libc::kill(pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH))
    });
    let Some(app) = live.next() else { return Ok(None) };
    if live.next().is_some() || !app.bundleURL().and_then(|u| u.path())
        .is_some_and(|s| s.to_string() == PATH) {
        return Err(());
    }
    Ok(Some(app))
}

// Darwin KERN_PROCARGS2 returns argc, executable, padding, argv, then environment.
fn matches_config(data: &[u8], cfg: &Config) -> Option<bool> {
    let count = i32::from_ne_bytes(data.get(..4)?.try_into().ok()?);
    if !(1..=4096).contains(&count) {
        return None;
    }
    let rest = data.get(4..)?;
    let rest = &rest[rest.iter().position(|b| *b == 0)?..];
    let mut parts = rest[rest.iter().position(|b| *b != 0)?..].split(|b| *b == 0);
    let args: Vec<_> = parts.by_ref().take(count as usize).collect();
    if args.len() != count as usize || args.contains(&&b""[..]) {
        return None;
    }
    if !cfg.args().iter().all(|s| args.contains(&s.as_bytes())) {
        return Some(false);
    }
    let env: Vec<_> = parts.take_while(|v| !v.is_empty()).collect();
    // macOS may redact the entire environment while returning a complete argv.
    // Both flags matched above. Missing visibility alone must never force a restart.
    if env.is_empty() {
        return Some(true);
    }
    Some(
        KEYS.iter()
            .enumerate()
            .all(|(i, k)| env.contains(&format!("{k}={}", cfg.env(i)).as_bytes())),
    )
}
fn inspect(pid: i32, cfg: &Config) -> Option<bool> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut data = zeroize::Zeroizing::new(vec![0u8; 1024 * 1024]);
    let mut n = data.len();
    // The kernel writes at most n bytes to the owned buffer. Never log raw environment.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            data.as_mut_ptr().cast(),
            &mut n,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    matches_config(data.get(..n)?, cfg)
}
fn snapshot(c: &Core) -> Value {
    let cfg = config(c);
    let eff = cfg.clone().effective(c);
    let app = current();
    let pid = app
        .as_ref()
        .ok()
        .and_then(|a| a.as_ref())
        .map(|a| a.processIdentifier());
    json!({"config":cfg,"address":eff.proxy,"network":c.proxy_url(),"valid":valid(&eff.proxy),
        "pid":pid,"running":pid.is_some(),"matched":pid.and_then(|p|inspect(p,&eff)),"port":c.client_proxy.port,
        "message":c.client_proxy.message,"busy":c.client_proxy.busy,"login":c.prefs()["openAtLogin"]})
}
fn emit(c: &Core) {
    for w in crate::windows::settings_windows(c) {
        let _ = w.emit("client-proxy-status", snapshot(c));
    }
}
pub fn panel_launch(c: &mut Core, args: &Value) -> Result<Value, AppError> {
    if c.client_proxy.busy || c.codex_switching {
        return Ok(json!({"message":"正在操作，请稍后再试"}));
    }
    let mode = match args["pid"].as_i64() {
        Some(pid) => {
            let Ok(Some(a)) = current() else { return Ok(json!({"message":"客户端状态已变化，请重新启动"})) };
            if i64::from(a.processIdentifier()) != pid {
                return Ok(json!({"message":"客户端状态已变化，请重新启动"}));
            }
            Mode::Restart(a.processIdentifier())
        }
        None => Mode::Manual,
    };
    c.client_proxy.panel_launch = true;
    begin(c, mode);
    Ok(Value::Null)
}

fn finish(c: &mut Core, msg: &str) {
    if std::mem::take(&mut c.client_proxy.panel_launch) {
        if let Some(w) = c.app.get_webview_window("panel") {
            let pid = if msg == "请确认重启客户端" {
                current().ok().flatten().map(|a| a.processIdentifier())
            } else { None };
            let _ = w.emit("panel-launch-result", json!({"message":msg,"pid":pid}));
        }
    }
    if let Some(done) = c.client_proxy.switch_done.take() {
        done(matches!(msg, "代理已配置" | "客户端已启动"));
    }
    let s = &mut c.client_proxy;
    s.busy = false;
    s.message = msg.into();
    if !msg.is_empty() {
        eprintln!("MeterNest ChatGPT: {msg}");
    }
    emit(c)
}
pub fn reset(c: &mut Core) {
    c.client_proxy.generation += 1;
    c.client_proxy.port = None;
    finish(c, "")
}
pub fn command(c: &mut Core, args: &Value) -> Result<Value, AppError> {
    let work = args["client"] == "workbuddy";
    let key = if work { "workbuddyClientProxy" } else { "clientProxy" };
    match args["action"].as_str() {
        Some("save") => {
            let mut cfg: Config = serde_json::from_value(args["config"].clone())
                .map_err(|_| AppError::message("代理设置无效"))?;
            cfg.bypass = cfg
                .bypass
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            cfg.proxy = cfg.proxy.trim().to_owned();
            if (!cfg.proxy.is_empty() && !valid(&cfg.proxy))
                || cfg.bypass.len() > 1024
                || cfg.bypass.contains([';', '\n', '\r', ' '])
            {
                return Err(AppError::message("请检查 HTTP 代理地址和绕过列表"));
            }
            c.store.set(key, json!(cfg))?;
            if work {
                c.client_proxy.work_test += 1;
                c.client_proxy.work_testing = false;
                c.client_proxy.work_port = None;
            } else { reset(c); }
        }
        Some("launch") if work => return launch_workbuddy(c),
        Some("test") if work => {
            let address = stored_config(c, key).effective(c).proxy;
            c.client_proxy.work_test += 1;
            let token = c.client_proxy.work_test;
            c.client_proxy.work_port = None;
            c.client_proxy.work_testing = valid(&address);
            if c.client_proxy.work_testing {
                let handle = c.handle.clone();
                c.handle.spawn_task(async move {
                    let ok = reachable(&address).await;
                    handle.post_job(Box::new(move |core| {
                        if core.client_proxy.work_test != token { return; }
                        core.client_proxy.work_testing = false;
                        core.client_proxy.work_port = Some((address, ok));
                        for w in crate::windows::settings_windows(core) {
                            let _ = w.emit("workbuddy-proxy-status", work_snapshot(core));
                        }
                    }));
                });
            }
        }
        Some("restart") if work => return Err(AppError::message("无效操作")),
        Some("test") => begin(c, Mode::Test),
        Some("launch") => begin(c, Mode::Manual),
        Some("restart") => {
            let pid = args["pid"]
                .as_i64()
                .and_then(|v| i32::try_from(v).ok())
                .ok_or_else(|| AppError::message("请重新检查客户端状态"))?;
            begin(c, Mode::Restart(pid))
        }
        Some("read") => (),
        _ => return Err(AppError::message("无效操作")),
    }
    Ok(if work { work_snapshot(c) } else { snapshot(c) })
}

const WORK_BUNDLE: &str = "com.tencent.workbuddy.mac";

fn work_snapshot(c: &Core) -> Value {
    let cfg = stored_config(c, "workbuddyClientProxy");
    let eff = cfg.clone().effective(c);
    let apps = App::runningApplicationsWithBundleIdentifier(&NSString::from_str(WORK_BUNDLE));
    let pid = apps.iter().find(|a| !a.isTerminated()).map(|a| a.processIdentifier());
    let port = c.client_proxy.work_port.as_ref()
        .filter(|(address, _)| address == &eff.proxy).map(|(_, ok)| *ok);
    let busy = c.client_proxy.work_testing;
    let message = match (busy, port) {
        (true, _) => "正在检查",
        (_, Some(true)) => "代理端口可连接",
        (_, Some(false)) => "代理端口不可连接",
        _ => "",
    };
    json!({"config":cfg,"network":c.proxy_url(),"active":eff.enabled,"valid":valid(&eff.proxy),
        "running":pid.is_some(),"matched":pid.and_then(|p| inspect(p,&eff)),
        "port":port,"message":message,"busy":busy})
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Manual,
    Restart(i32),
    Test,
}
fn updating() -> bool {
    !std::path::Path::new("/Applications/ChatGPT.app/Contents/MacOS/ChatGPT").is_file()
        || App::runningApplicationsWithBundleIdentifier(&NSString::from_str(
            "org.sparkle-project.Sparkle.Updater",
        ))
        .iter()
        .any(|a| {
            a.bundleURL()
                .and_then(|u| u.path())
                .is_some_and(|s| s.to_string().starts_with(PATH))
        })
}
type SwitchDone = Box<dyn FnOnce(bool) + Send>;

pub struct SwitchPlan {
    pid: Option<i32>,
    cfg: Config,
    handle: crate::core::CoreHandle,
}

fn switch_error() -> AppError {
    AppError::message("客户端状态已变化，请重新确认切换。")
}

fn confirmed_pid(expected: Option<i32>, live: Option<i32>) -> bool {
    expected == live && expected.is_none_or(|pid| pid > 0)
}

fn check_client(pid: Option<i32>) -> Result<Option<Retained<App>>, AppError> {
    let app = current().map_err(|_| switch_error())?;
    if !confirmed_pid(pid, app.as_ref().map(|a| a.processIdentifier()))
        || app.as_ref().is_some_and(|a| !a.isFinishedLaunching())
        || !App::runningApplicationsWithBundleIdentifier(&NSString::from_str("com.openai.chat")).is_empty()
    {
        return Err(switch_error());
    }
    if updating() && (pid.is_some() || std::path::Path::new(PATH).exists()) {
        return Err(AppError::message("客户端正在更新或不可用，请稍后重试。"));
    }
    Ok(app)
}

fn progress(c: &Core, stage: &str) {
    for w in crate::windows::settings_windows(c) {
        let _ = w.emit("codex-switch-progress", json!({"stage":stage}));
    }
}

impl SwitchPlan {
    pub fn new(c: &Core, pid: Option<i32>) -> Result<Self, AppError> {
        check_client(pid)?;
        Ok(Self { pid, cfg: config(c).effective(c), handle: c.handle.clone() })
    }

    pub async fn prepare(&self) -> Result<(), AppError> {
        if self.pid.is_some() && self.cfg.enabled && !reachable(&self.cfg.proxy).await {
            return Err(AppError::message("代理不可用，未退出 Codex。"));
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let pid = self.pid;
        let cfg = self.cfg.clone();
        self.handle.post_job(Box::new(move |c| {
            let result = check_client(pid).and_then(|app| {
                if !c.codex_switching || cfg != config(c).effective(c) {
                    return Err(switch_error());
                }
                if let Some(app) = app {
                    progress(c, "quit");
                    if !app.terminate() {
                        return Err(AppError::message("Codex 拒绝退出，未切换账号。"));
                    }
                }
                Ok(())
            });
            let _ = tx.send(result);
        }));
        rx.await.map_err(|_| switch_error())??;
        if let Some(pid) = pid {
            wait_for_exit(Duration::from_secs(30), || {
                (unsafe { libc::kill(pid, 0) }) == -1
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                    && App::runningApplicationsWithBundleIdentifier(&NSString::from_str(ID)).is_empty()
            }).await?;
        }
        check_client(None)?;
        self.handle.post_job(Box::new(|c| progress(c, "switch")));
        Ok(())
    }

    pub fn resume(self, c: &mut Core, done: SwitchDone) {
        if self.pid.is_none() {
            return done(true);
        }
        if self.cfg != config(c).effective(c) || c.client_proxy.busy {
            return done(false);
        }
        progress(c, if self.cfg.enabled { "proxy" } else { "launch" });
        c.client_proxy.switch_done = Some(done);
        if self.cfg.enabled {
            begin(c, Mode::Manual);
        } else {
            c.client_proxy.busy = true;
            c.client_proxy.generation += 1;
            launch(c, self.cfg);
        }
    }
}

async fn wait_for_exit(limit: Duration, mut exited: impl FnMut() -> bool) -> Result<(), AppError> {
    tokio::time::timeout(limit, async {
        while !exited() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.map_err(|_| AppError::message("等待 Codex 退出超时，未切换账号。"))
}

async fn reachable(proxy: &str) -> bool {
    if !valid(proxy) { return false; }
    let u = url::Url::parse(proxy).unwrap();
    let host = u.host_str().unwrap().trim_matches(['[', ']']);
    matches!(tokio::time::timeout(Duration::from_secs(2),
        tokio::net::TcpStream::connect((host, u.port_or_known_default().unwrap()))
    ).await, Ok(Ok(_)))
}

fn begin(c: &mut Core, mode: Mode) {
    if c.client_proxy.busy || c.codex_switching {
        return;
    }
    let cfg = config(c).effective(c);
    if !cfg.enabled && mode != Mode::Test {
        c.client_proxy.busy = true;
        c.client_proxy.generation += 1;
        return apply(c, cfg, mode);
    }
    if !valid(&cfg.proxy) {
        return finish(c, "请配置 HTTP 代理");
    }
    c.client_proxy.busy = true;
    c.client_proxy.generation += 1;
    let g = c.client_proxy.generation;
    c.client_proxy.message = "正在检查".into();
    emit(c);
    let h = c.handle.clone();
    c.handle.spawn_task(async move {
        let ok = reachable(&cfg.proxy).await;
        h.post_job(Box::new(move |c| {
            if g != c.client_proxy.generation {
                return;
            }
            c.client_proxy.port = Some(ok);
            if !ok {
                return finish(c, "代理端口不可连接");
            }
            if mode == Mode::Test {
                return finish(c, "代理端口可连接");
            }
            apply(c, cfg, mode)
        }))
    });
}
fn apply(c: &mut Core, cfg: Config, mode: Mode) {
    if c.codex_switching || updating() || config(c).effective(c) != cfg {
        return finish(c, "客户端暂不可用");
    }
    let Ok(instance) = current() else {
        return finish(c, "客户端路径或实例异常");
    };
    let Some(a) = instance else {
        if mode == Mode::Manual {
            return launch(c, cfg);
        }
        return finish(c, "");
    };
    let pid = a.processIdentifier();
    if !a.isFinishedLaunching() {
        return finish(c, "");
    }
    if !cfg.enabled {
        a.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
        return finish(c, "客户端已启动");
    }
    match inspect(pid, &cfg) {
        None => return finish(c, "无法确认启动参数"),
        Some(true) => {
            if matches!(mode, Mode::Manual | Mode::Restart(_)) {
                a.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
            }
            return finish(c, "代理已配置");
        }
        _ => (),
    }
    if mode == Mode::Manual || matches!(mode,Mode::Restart(p) if p!=pid) {
        return finish(c, "请确认重启客户端");
    }
    let now = now_ms();
    if now.saturating_sub(c.store.get("clientProxyRestart").as_i64().unwrap_or(0)) < 60000 {
        return finish(c, "重启保护中");
    }
    if c.store.set("clientProxyRestart", json!(now)).is_err() {
        return finish(c, "无法保存重启记录");
    }
    if !a.terminate() {
        return finish(c, "客户端拒绝退出");
    }
    // Only a user-confirmed restart may wait for this particular process to exit.
    let generation = c.client_proxy.generation;
    let handle = c.handle.clone();
    c.handle.spawn_task(async move {
        let exited = wait_for_exit(Duration::from_secs(30), || {
            (unsafe { libc::kill(pid, 0) }) == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        }).await;
        handle.post_job(Box::new(move |c| {
            if generation != c.client_proxy.generation || !c.client_proxy.busy { return; }
            if exited.is_err() { return finish(c, "等待退出超时"); }
            launch(c, cfg);
        }));
    });
}
fn open_application(path: &str, cfg: &Config) {
    let conf = NSWorkspaceOpenConfiguration::configuration();
    if cfg.enabled {
        let keys = KEYS.map(NSString::from_str);
        let vals: Vec<_> = (0..8).map(|i| NSString::from_str(cfg.env(i))).collect();
        let env = NSDictionary::<NSString, NSString>::from_slices(
            &keys.iter().map(|v| &**v).collect::<Vec<_>>(),
            &vals.iter().map(|v| &**v).collect::<Vec<_>>(),
        );
        conf.setEnvironment(&env);
        conf.setArguments(&NSArray::from_retained_slice(
            &cfg.args().map(|s| NSString::from_str(&s)),
        ));
    }
    conf.setCreatesNewApplicationInstance(false);
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &NSURL::fileURLWithPath(&NSString::from_str(path)),
        &conf,
        None,
    );
}

pub(crate) fn launch_workbuddy(c: &Core) -> Result<Value, AppError> {
    if c.workbuddy_accounts.switching {
        return Err(AppError::message("正在切换账号…"));
    }
    let running = App::runningApplicationsWithBundleIdentifier(&NSString::from_str(WORK_BUNDLE));
    if let Some(app) = running.iter().find(|a| !a.isTerminated()) {
        app.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
        return Ok(json!({"message":"WorkBuddy 已运行，代理设置在下次启动时生效。"}));
    }
    let path = std::iter::once(std::path::PathBuf::from("/Applications/WorkBuddy.app"))
        .chain(dirs::home_dir().map(|home| home.join("Applications/WorkBuddy.app")))
        .find(|path| objc2_foundation::NSBundle::bundleWithPath(&NSString::from_str(&path.to_string_lossy()))
            .and_then(|b| b.bundleIdentifier()).is_some_and(|id| id.to_string() == WORK_BUNDLE))
        .ok_or_else(|| AppError::message("未找到 WorkBuddy 客户端。"))?;
    let cfg = stored_config(c, "workbuddyClientProxy").effective(c);
    open_application(&path.to_string_lossy(), &cfg);
    Ok(json!({"message":if cfg.enabled { "正在使用代理启动 WorkBuddy…" } else { "正在启动 WorkBuddy…" }}))
}

fn launch(c: &mut Core, cfg: Config) {
    if c.codex_switching
        || updating()
        || !matches!(current(), Ok(None))
        || cfg != config(c).effective(c)
    {
        return finish(c, "已取消启动");
    }
    let path = NSString::from_str(PATH);
    if !objc2_foundation::NSBundle::bundleWithPath(&path)
        .and_then(|b| b.bundleIdentifier())
        .is_some_and(|id| id.to_string() == ID)
    {
        return finish(c, "客户端路径或实例异常");
    }
    c.client_proxy.plain_launch = !cfg.enabled;
    open_application(PATH, &cfg);
    verify_requested_launch(c, c.client_proxy.generation, 60);
}

// Check only launches requested by MeterNest. Never react to external launches.
fn verify_requested_launch(c: &Core, generation: u64, attempts: u8) {
    c.handle.post_after(250, Box::new(move |c| {
        if generation != c.client_proxy.generation || !c.client_proxy.busy { return; }
        if attempts <= 1 || matches!(current(), Ok(Some(app)) if app.isFinishedLaunching()) {
            verify(c);
        } else {
            verify_requested_launch(c, generation, attempts - 1);
        }
    }));
}
fn verify(c: &mut Core) {
    if c.client_proxy.plain_launch {
        let running = matches!(current(), Ok(Some(_)));
        return finish(c, if running { "客户端已启动" } else { "未能确认客户端启动" });
    }
    let ok = current()
        .ok()
        .flatten()
        .and_then(|a| inspect(a.processIdentifier(), &config(c).effective(c)))
        == Some(true);
    finish(
        c,
        if ok {
            "代理已配置"
        } else {
            "未能验证代理，已停止重试"
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_launch_requires_enabled_and_valid_address() {
        for (enabled, address, expected) in [
            (true, "http://127.0.0.1:7899", true),
            (false, "http://127.0.0.1:7899", false),
            (true, "  ", false), (false, "", false), (true, "invalid", false),
        ] {
            let cfg = Config { enabled, proxy: address.into(), ..fixture() }.resolve();
            assert_eq!(cfg.enabled, expected);
        }
    }

    #[test]
    fn switch_requires_the_confirmed_instance() {
        assert!(confirmed_pid(None, None));
        assert!(confirmed_pid(Some(42), Some(42)));
        assert!(!confirmed_pid(Some(42), Some(43)));
        assert!(!confirmed_pid(None, Some(43)));
        assert!(!confirmed_pid(Some(42), None));
        assert!(!confirmed_pid(Some(-1), Some(-1)));
    }

    #[tokio::test]
    async fn switch_waits_for_exit_and_aborts_on_timeout() {
        let mut checks = 0;
        wait_for_exit(Duration::from_secs(2), || {
            checks += 1;
            checks == 2
        }).await.unwrap();
        assert_eq!(checks, 2);
        assert!(wait_for_exit(Duration::from_millis(10), || false).await.is_err());
    }

    #[tokio::test]
    async fn switch_validates_the_proxy_before_quitting() {
        assert!(!reachable("").await);
        let port = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", port.local_addr().unwrap());
        assert!(reachable(&url).await);
        drop(port);
        assert!(!reachable(&url).await);
    }

    fn fixture() -> Config {
        Config {
            enabled: true,
            follow: false,
            proxy: "http://127.0.0.1:7899".into(),
            bypass: "localhost,127.0.0.1,::1".into(),
        }
    }
    #[test]
    fn legacy_proxy_settings_ignore_removed_option() {
        let mut saved = json!(fixture());
        saved["dock"] = json!(true);
        let cfg: Config = serde_json::from_value(saved).unwrap();
        assert!(json!(cfg).get("dock").is_none());
        assert!(cfg == fixture());
    }

    #[test]
    fn proxy_validation() {
        assert!(valid(&fixture().proxy));
        for bad in [
            "",
            "http://user:password@localhost",
            "socks5://localhost",
            "http://localhost:0",
            "http://localhost/path",
            "http://localhost;direct://",
        ] {
            assert!(!valid(bad));
        }
    }
    #[test]
    fn exact_args_and_environment() {
        let cfg = fixture();
        let mut bytes = 3i32.to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/App\0\0App\0");
        assert_eq!(
            cfg.args()[1],
            "--proxy-bypass-list=localhost;127.0.0.1;[::1]"
        );
        for arg in cfg.args() {
            bytes.extend_from_slice(arg.as_bytes());
            bytes.push(0)
        }
        assert_eq!(matches_config(&bytes, &cfg), Some(true));
        for (i, k) in KEYS.iter().enumerate() {
            bytes.extend_from_slice(format!("{k}={}\0", cfg.env(i)).as_bytes());
        }
        assert_eq!(matches_config(&bytes, &cfg), Some(true));
        let n = bytes.len();
        bytes[n - 2] = b'2';
        assert_eq!(matches_config(&bytes, &cfg), Some(false));
        assert_eq!(matches_config(&bytes[..8], &cfg), None);
    }
    #[test]
    fn inspect_disposable_process() {
        use std::process::{Command, Stdio};
        let cfg = fixture();
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear()
            .args(["-c", "read line", "fixture"])
            .args(cfg.args())
            .stdin(Stdio::piped());
        for (i, k) in KEYS.iter().enumerate() {
            cmd.env(k, cfg.env(i));
        }
        let mut child = cmd.spawn().unwrap();
        let result = inspect(child.id() as i32, &cfg);
        drop(child.stdin.take());
        child.wait().unwrap();
        assert_eq!(result, Some(true));
    }
    #[test]
    fn missing_flags_are_mismatch() {
        let mut bytes = 1i32.to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/App\0\0App\0HOME=/tmp\0");
        assert_eq!(matches_config(&bytes, &fixture()), Some(false))
    }
}
