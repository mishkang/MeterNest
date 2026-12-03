use crate::desktop::{AppHandle, Result};
use crate::error::AppError;
use windows::{
    core::{IInspectable, HSTRING},
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
};

pub fn show(app: &AppHandle, title: &str, body: &str) -> Result<()> {
    let core = app.core().cloned();
    let title = escape(title);
    let body = escape(body);
    use windows::Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let uninitialize = match initialized {
        Ok(()) => true,
        Err(error) if error.code() == RPC_E_CHANGED_MODE => false,
        Err(error) => return Err(AppError::message(error.to_string())),
    };
    let result: windows::core::Result<()> = (|| {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{title}</text><text>{body}</text></binding></visual></toast>"
        )))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, _| {
                if let Some(core) = &core {
                    core.post_job(Box::new(crate::monitor::open_feed_from_notification));
                }
                Ok(())
            },
        ))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
            crate::constants::APP_ID,
        ))?
        .Show(&toast)
    })();
    if uninitialize {
        unsafe { RoUninitialize() };
    }
    result.map_err(|err| AppError::message(err.to_string()))
}
fn escape(value: &str) -> String {
    value
        .chars()
        .filter(|ch| *ch == '\n' || *ch == '\t' || !ch.is_control())
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
