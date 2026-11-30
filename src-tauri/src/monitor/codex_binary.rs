use std::path::PathBuf;

/// codex-binary.js findCodex: application-bundled CLI first, then PATH,
/// Homebrew and user-local candidates. Re-discovered on every query.
#[cfg(target_os = "macos")]
pub fn find_codex() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let mut candidates: Vec<PathBuf> = vec![
        PathBuf::from("/Applications/Codex.app/Contents/Resources/codex"),
        PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex"),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            if directory.is_absolute() {
                candidates.push(directory.join("codex"));
            }
        }
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/codex"));
    candidates.push(PathBuf::from("/usr/local/bin/codex"));
    candidates.push(home.join(".local/bin/codex"));
    let mut seen = std::collections::HashSet::new();
    candidates
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .find(|path| is_executable_file(path))
}

#[cfg(target_os = "macos")]
fn is_executable_file(path: &PathBuf) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

#[cfg(target_os = "windows")]
pub fn find_codex() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("METERNEST_CODEX_BIN") {
        let executable = PathBuf::from(path);
        return valid_exe(&executable).then_some(executable);
    }
    if let Some(local) = dirs::data_local_dir() {
        let binaries = local.join("OpenAI/Codex/bin");
        if let Some(executable) = std::fs::read_dir(&binaries).ok().into_iter().flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("codex.exe"))
            .chain([binaries.join("codex.exe")])
            .filter(|path| valid_exe(path))
            .max_by_key(|path| path.metadata().and_then(|metadata| metadata.modified()).ok())
        {
            return Some(executable);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("codex.exe"))
        .find(|executable| valid_exe(executable))
}

#[cfg(target_os = "windows")]
fn valid_exe(path: &std::path::Path) -> bool {
    path.is_absolute()
        && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && path.metadata().is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}
