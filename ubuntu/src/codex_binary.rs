use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub fn find_codex() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("METERNEST_CODEX_BIN").map(PathBuf::from) {
        return executable(&path).then_some(path);
    }
    let desktop = PathBuf::from("/usr/lib/chatgpt/resources/codex");
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::iter::once(desktop)
        .chain(std::env::split_paths(&path).map(|dir| dir.join("codex")))
        .chain(dirs::home_dir().into_iter().flat_map(|home| {
            [
                home.join(".local/bin/codex"),
                home.join(".npm-global/bin/codex"),
            ]
        }))
        .find(|path| executable(path))
}

fn executable(path: &Path) -> bool {
    path.is_absolute()
        && path
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}
