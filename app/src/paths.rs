use crate::desktop::AppHandle;
use std::path::PathBuf;

fn resource_path(relative: &str) -> Option<PathBuf> {
    let bundle = std::env::current_exe().ok()?.parent()?.parent()?.join("Resources");
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    [bundle.join(relative), bundle.join("resources").join(relative), dev.join(relative),
        dev.join("resources").join(relative)]
        .into_iter().find(|path|path.is_file())
}

pub fn wake_helper_path(_app: &AppHandle) -> Option<PathBuf> {
    resource_path("bin/meternest-wake-helper")
}

pub fn workbuddy_query_script(_app: &AppHandle) -> Option<PathBuf> {
    resource_path("workbuddy/codex-monitor/runtime-bridge.cjs")
}
