//! Where keys are kept: the place that the system has for them, and nowhere else. Each
//! belongs to the host it is for.

pub use here::{drop, get, put};

/// What the entry is called for somebody who looks through them.
#[cfg(any(target_os = "linux", windows))]
fn label(host: &str) -> String {
    format!("Jie {host}")
}

/// Over D-Bus: the keyring of GNOME, the wallet of KDE, or KeePassXC.
#[cfg(target_os = "linux")]
mod here {
    use super::super::Result;
    use super::super::dbus::{Bus, Value, any, text};
    use jie_core::ui::tr;
    use std::time::{Duration, Instant};

    const TO: &str = "org.freedesktop.secrets";
    const ROOT: &str = "/org/freedesktop/secrets";

    fn part(name: &str) -> String {
        format!("org.freedesktop.Secret.{name}")
    }

    struct Vault {
        bus: Bus,
        session: Value,
    }

    fn marks(host: &str) -> Value {
        let pair = |k: &str, v: &str| Value::Entry(Box::new(text(k)), Box::new(text(v)));
        Value::Array("{ss}".into(), vec![pair("application", "jie"), pair("host", host)])
    }

    fn paths(v: Option<&Value>) -> Vec<Value> {
        v.map_or(Vec::new(), |v| v.items().to_vec())
    }

    impl Vault {
        fn open() -> Result<Vault> {
            let none = || tr("这台电脑没有保管密码的服务", "Nothing on this computer keeps passwords");
            let mut bus = Bus::connect().map_err(|_| none())?;
            let rule = "type='signal',interface='org.freedesktop.Secret.Prompt',member='Completed'";
            bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", vec![text(rule)], 5)?;
            let a = bus.call(TO, ROOT, &part("Service"), "OpenSession", vec![text("plain"), any(text(""))], 25).map_err(|_| none())?;
            let session = a.into_iter().nth(1).ok_or(none())?;
            Ok(Vault { bus, session })
        }

        fn ask(&mut self, what: &str, body: Vec<Value>) -> Result<Vec<Value>> {
            self.bus.call(TO, ROOT, &part("Service"), what, body, 25)
        }

        /// The system wants to hear from the person first.
        fn prompt(&mut self, p: Option<&Value>) -> Result<()> {
            let Some(path) = p.and_then(|p| p.str()).filter(|p| *p != "/").map(String::from) else { return Ok(()) };
            self.bus.call(TO, &path, &part("Prompt"), "Prompt", vec![text("")], 25)?;
            let end = Instant::now() + Duration::from_secs(180);
            loop {
                let m = match self.bus.waiting.pop_front() {
                    Some(m) => m,
                    None => self.bus.receive(end)?,
                };
                if m.member == "Completed" && m.path == path {
                    return match m.body.first() {
                        Some(Value::Bool(false)) => Ok(()),
                        _ => Err(tr("密码柜没有打开", "The keyring stayed locked").into()),
                    };
                }
            }
        }

        fn unlock(&mut self, what: Vec<Value>) -> Result<()> {
            let a = self.ask("Unlock", vec![Value::Array("o".into(), what)])?;
            self.prompt(a.get(1))
        }

        fn find(&mut self, host: &str) -> Result<Vec<Value>> {
            let a = self.ask("SearchItems", vec![marks(host)])?;
            let (mut open, shut) = (paths(a.first()), paths(a.get(1)));
            if open.is_empty() && !shut.is_empty() {
                self.unlock(shut.clone())?;
                open = shut;
            }
            Ok(open)
        }
    }

    pub fn get(host: &str) -> Result<Option<String>> {
        let mut v = Vault::open()?;
        let Some(item) = v.find(host)?.into_iter().next() else { return Ok(None) };
        let session = v.session.clone();
        let a = v.bus.call(TO, item.str().unwrap_or_default(), &part("Item"), "GetSecret", vec![session], 25)?;
        let bytes = a.first().and_then(|s| s.items().get(2)).map_or(Vec::new(), |b| b.items().to_vec());
        let bytes: Vec<u8> = bytes.iter().filter_map(|b| if let Value::Byte(b) = b { Some(*b) } else { None }).collect();
        Ok(String::from_utf8(bytes).ok().filter(|t| !t.is_empty()))
    }

    pub fn put(host: &str, key: &str) -> Result<()> {
        let mut v = Vault::open()?;
        let a = v.ask("ReadAlias", vec![text("default")])?;
        let home = a.first().and_then(|p| p.str()).filter(|p| *p != "/").unwrap_or("/org/freedesktop/secrets/collection/login").to_string();
        v.unlock(vec![Value::Path(home.clone())])?;
        let about = Value::Array(
            "{sv}".into(),
            [(part("Item.Label"), text(super::label(host))), (part("Item.Attributes"), marks(host))]
                .into_iter()
                .map(|(k, v)| Value::Entry(Box::new(text(k)), Box::new(any(v))))
                .collect(),
        );
        let bytes = Value::Array("y".into(), key.bytes().map(Value::Byte).collect());
        let secret = Value::Struct(vec![v.session.clone(), Value::Array("y".into(), vec![]), bytes, text("text/plain")]);
        let a = v.bus.call(TO, &home, &part("Collection"), "CreateItem", vec![about, secret, Value::Bool(true)], 25)?;
        v.prompt(a.get(1))
    }

    pub fn drop(host: &str) -> Result<()> {
        let mut v = Vault::open()?;
        for item in v.find(host)? {
            let a = v.bus.call(TO, item.str().unwrap_or_default(), &part("Item"), "Delete", vec![], 25)?;
            v.prompt(a.first())?;
        }
        Ok(())
    }
}

/// The login keychain.
#[cfg(target_os = "macos")]
mod here {
    use super::super::Result;
    use jie_core::ui::tr;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, ProtocolObject};
    use objc2_foundation::{NSCopying, NSData, NSMutableDictionary, NSNumber, NSString};

    type Query = Retained<NSMutableDictionary<NSString, AnyObject>>;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecClass: &'static NSString;
        static kSecClassGenericPassword: &'static NSString;
        static kSecAttrService: &'static NSString;
        static kSecAttrAccount: &'static NSString;
        static kSecAttrLabel: &'static NSString;
        static kSecValueData: &'static NSString;
        static kSecReturnData: &'static NSString;
        fn SecItemAdd(q: &NSMutableDictionary<NSString, AnyObject>, r: *mut *mut NSData) -> i32;
        fn SecItemCopyMatching(q: &NSMutableDictionary<NSString, AnyObject>, r: *mut *mut NSData) -> i32;
        fn SecItemDelete(q: &NSMutableDictionary<NSString, AnyObject>) -> i32;
    }

    const NOT_THERE: i32 = -25300;

    fn set(q: &Query, k: &NSString, v: &AnyObject) {
        let k: &ProtocolObject<dyn NSCopying> = ProtocolObject::from_ref(k);
        unsafe { q.setObject_forKey(v, k) };
    }

    fn query(host: &str) -> Query {
        let q = NSMutableDictionary::new();
        unsafe {
            set(&q, kSecClass, kSecClassGenericPassword);
            set(&q, kSecAttrService, &NSString::from_str("Jie"));
            set(&q, kSecAttrAccount, &NSString::from_str(host));
        }
        q
    }

    fn fine(status: i32) -> Result<()> {
        match status {
            0 | NOT_THERE => Ok(()),
            s => Err(format!("{} ({s})", tr("钥匙串没有答应", "The keychain refused")).into()),
        }
    }

    pub fn get(host: &str) -> Result<Option<String>> {
        let q = query(host);
        let mut d: *mut NSData = std::ptr::null_mut();
        let status = unsafe {
            set(&q, kSecReturnData, &NSNumber::new_bool(true));
            SecItemCopyMatching(&q, &mut d)
        };
        fine(status)?;
        let d = unsafe { Retained::from_raw(d) };
        Ok(d.and_then(|d| String::from_utf8(d.to_vec()).ok()).filter(|t| !t.is_empty()))
    }

    pub fn put(host: &str, key: &str) -> Result<()> {
        drop(host)?;
        let q = query(host);
        let status = unsafe {
            set(&q, kSecAttrLabel, &NSString::from_str(&format!("Jie {host}")));
            set(&q, kSecValueData, &NSData::with_bytes(key.as_bytes()));
            SecItemAdd(&q, std::ptr::null_mut())
        };
        fine(status)
    }

    pub fn drop(host: &str) -> Result<()> {
        fine(unsafe { SecItemDelete(&query(host)) })
    }
}

/// The Credential Manager.
#[cfg(windows)]
mod here {
    use super::super::Result;
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    };
    use windows::core::{HSTRING, PWSTR};

    fn name(host: &str) -> HSTRING {
        HSTRING::from(super::label(host))
    }

    pub fn get(host: &str) -> Result<Option<String>> {
        unsafe {
            let mut c: *mut CREDENTIALW = std::ptr::null_mut();
            match CredReadW(&name(host), CRED_TYPE_GENERIC, None, &mut c) {
                Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
                r => r?,
            }
            let d = std::slice::from_raw_parts((*c).CredentialBlob, (*c).CredentialBlobSize as usize).to_vec();
            CredFree(c as _);
            Ok(String::from_utf8(d).ok().filter(|t| !t.is_empty()))
        }
    }

    pub fn put(host: &str, key: &str) -> Result<()> {
        let (mut target, mut user): (Vec<u16>, Vec<u16>) = (super::label(host).encode_utf16().chain([0]).collect(), "Jie\0".encode_utf16().collect());
        let mut d = key.as_bytes().to_vec();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlob: d.as_mut_ptr(),
            CredentialBlobSize: d.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        Ok(unsafe { CredWriteW(&c, 0) }?)
    }

    pub fn drop(host: &str) -> Result<()> {
        match unsafe { CredDeleteW(&name(host), CRED_TYPE_GENERIC, None) } {
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            r => Ok(r?),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Only on machines that are for testing: it writes into the real place.
    #[test]
    fn a_key_is_kept_and_forgotten() {
        if std::env::var_os("JIE_VAULT").is_none() {
            return;
        }
        let host = "test.jie.invalid";
        super::put(host, "first").unwrap();
        super::put(host, "second Ü").unwrap();
        assert_eq!(super::get(host).unwrap().as_deref(), Some("second Ü"));
        assert_eq!(super::get("other.jie.invalid").unwrap(), None);
        super::drop(host).unwrap();
        assert_eq!(super::get(host).unwrap(), None);
        super::drop(host).unwrap();
    }
}
