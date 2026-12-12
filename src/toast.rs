//! A Windows toast for 日期提醒 (reminders.rs): Quiet is an unpackaged app, so its own
//! AppUserModelID is registered under the current user (HKCU\Software\Classes\AppUserModelId,
//! a name and the app's icon) and the toast goes to a notifier for it. The process keeps the
//! taskbar identity the installer's shortcuts give it (GPUI's `set_app_identity` would set one of
//! its own and split a pinned Quiet from its windows). Focus assist (勿扰) and 设置 › 系统 › 通知
//! still decide whether it shows; it waits in the notification centre either way.

const ID: &str = "com.s1dashu.quietmd";

pub fn show(title: &str, body: &str) -> windows::core::Result<()> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;
    register();
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(format!("<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", esc(title), esc(body))))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(ID))?.Show(&toast)
}

/// Once a launch: the name and icon a toast shows (the icon a PNG beside the preferences).
fn register() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let icon = crate::store::Store::settings_dir().join("toast-icon.png");
        if !icon.exists() { let _ = std::fs::create_dir_all(icon.parent().unwrap()); let _ = std::fs::write(&icon, include_bytes!("../assets/branding/app-icon.png")); }
        let r = windows_registry::CURRENT_USER.create(format!(r"Software\Classes\AppUserModelId\{ID}")).and_then(|k| {
            k.set_string("DisplayName", "Quiet")?;
            k.set_string("IconUri", icon.to_string_lossy().as_ref())
        });
        if let Err(e) = r { crate::logging::write(&format!("toast: register: {e}")) }
    });
}
