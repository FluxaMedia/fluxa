use serde_json::Value;

pub fn deliver(notice: &Value) {
    if notice["type"] != "show" {
        return;
    }
    let text = |key: &str| notice[key].as_str().unwrap_or_default().to_owned();
    let (title, body) = (text("title"), text("body"));
    std::thread::spawn(move || {
        if let Err(error) = show(&title, &body) {
            eprintln!("[fluxa-desktop] notification not shown: {error}");
        }
    });
}

#[cfg(target_os = "linux")]
fn show(title: &str, body: &str) -> zbus::Result<()> {
    use std::collections::HashMap;
    let body = body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let hints = HashMap::from([("desktop-entry", zbus::zvariant::Value::from("fluxa"))]);
    let actions: [&str; 0] = [];
    let service = "org.freedesktop.Notifications";
    let bus = pollster::block_on(zbus::Connection::session())?;
    pollster::block_on(bus.call_method(
        Some(service),
        "/org/freedesktop/Notifications",
        Some(service),
        "Notify",
        &(
            "Fluxa",
            0u32,
            "fluxa",
            title,
            body.as_str(),
            &actions[..],
            hints,
            -1i32,
        ),
    ))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn show(title: &str, body: &str) -> windows::core::Result<()> {
    use windows::UI::Notifications::{
        ToastNotification, ToastNotificationManager, ToastTemplateType,
    };
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::core::{HSTRING, h, w};

    let name: Vec<u16> = "Fluxa\0".encode_utf16().collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Classes\\AppUserModelId\\Fluxa.Desktop"),
            w!("DisplayName"),
            REG_SZ.0,
            Some(name.as_ptr().cast()),
            size_of_val(name.as_slice()) as u32,
        )
        .ok()?;
    }
    let xml = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
    let lines = xml.GetElementsByTagName(h!("text"))?;
    for (index, line) in [title, body].into_iter().enumerate() {
        let text = xml.CreateTextNode(&HSTRING::from(line))?;
        lines.Item(index as u32)?.AppendChild(&text)?;
    }
    ToastNotificationManager::CreateToastNotifierWithId(h!("Fluxa.Desktop"))?
        .Show(&ToastNotification::CreateToastNotification(&xml)?)
}

#[cfg(target_os = "macos")]
#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

#[cfg(target_os = "macos")]
fn show(title: &str, body: &str) -> Result<(), String> {
    use block2::{Block, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use std::ffi::CString;

    const SOUND_AND_ALERT: usize = 1 << 1 | 1 << 2;
    let string = |text: &str| -> Result<Retained<AnyObject>, String> {
        let text = CString::new(text).map_err(|error| error.to_string())?;
        Ok(unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] })
    };
    let (title, body, id) = (
        string(title)?,
        string(body)?,
        string(&format!("{title}{body}"))?,
    );
    unsafe {
        let bundle: Retained<AnyObject> = msg_send![class!(NSBundle), mainBundle];
        let bundle_id: Option<Retained<AnyObject>> = msg_send![&*bundle, bundleIdentifier];
        if bundle_id.is_none() {
            return Err("Fluxa is not running from its app bundle".to_owned());
        }
        let center: Retained<AnyObject> =
            msg_send![class!(UNUserNotificationCenter), currentNotificationCenter];
        let content: Retained<AnyObject> = msg_send![class!(UNMutableNotificationContent), new];
        let _: () = msg_send![&*content, setTitle: &*title];
        let _: () = msg_send![&*content, setBody: &*body];
        let trigger: Option<&AnyObject> = None;
        let request: Retained<AnyObject> = msg_send![
            class!(UNNotificationRequest),
            requestWithIdentifier: &*id,
            content: &*content,
            trigger: trigger
        ];
        let poster = center.clone();
        let answered = RcBlock::new(move |granted: Bool, _: *mut AnyObject| {
            if granted.as_bool() {
                let done: Option<&Block<dyn Fn(*mut AnyObject)>> = None;
                let _: () = msg_send![&*poster, addNotificationRequest: &*request, withCompletionHandler: done];
            }
        });
        let _: () = msg_send![
            &*center,
            requestAuthorizationWithOptions: SOUND_AND_ALERT,
            completionHandler: &*answered
        ];
    }
    Ok(())
}
