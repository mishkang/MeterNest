use std::io::ErrorKind;
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

pub const TRAY_ONLY_ARG: &str = "--tray-only";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const LABEL: &str = "MeterNest";

pub struct LoginStartup {
    packaged: bool,
}

impl LoginStartup {
    pub fn new(packaged: bool) -> Self {
        Self { packaged }
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        let current_user = RegKey::predef(HKEY_CURRENT_USER);
        if enabled {
            if !self.packaged {
                return Err("开机启动仅在已安装的正式应用中可用".into());
            }
            let executable = std::env::current_exe().map_err(|err| err.to_string())?;
            let mut command = std::ffi::OsString::from("\"");
            command.push(executable.as_os_str());
            command.push("\" ");
            command.push(TRAY_ONLY_ARG);
            let (key, _) = current_user.create_subkey(RUN).map_err(|err| err.to_string())?;
            key.set_value(LABEL, &command).map_err(|err| err.to_string())
        } else {
            match current_user.open_subkey_with_flags(RUN, winreg::enums::KEY_SET_VALUE)
                .and_then(|key| key.delete_value(LABEL))
            {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err.to_string()),
            }
        }
    }

    pub fn was_opened_at_login(&self, argv: &[String]) -> bool {
        argv.iter().any(|arg| arg == TRAY_ONLY_ARG)
    }

    pub fn reconcile(&self) {
        if self.packaged {
            let _ = self.set_enabled(true);
        }
    }
}
