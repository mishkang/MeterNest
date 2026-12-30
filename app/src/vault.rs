//! Only MeterNest-owned sessions belong here. The native Codex store remains independent.
use crate::{codex_accounts::storage, error::AppError, workbuddy};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::{rngs::OsRng, RngCore};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
    sync::Mutex,
};
use zeroize::Zeroizing;

pub(crate) const MASTER: &str = "MeterNest Accounts";
pub(crate) const KEY_ID: &str = "master-v1";
const HEADER: &[u8] = b"MeterNest-Accounts-v1:";
type Secret = Zeroizing<[u8; 32]>;
type Entries = BTreeMap<String, String>;
type Result<T> = std::result::Result<T, AppError>;
static KEY: Mutex<Option<Secret>> = Mutex::new(None);

fn invalid() -> AppError {
    AppError::message("无法解密账号数据，请检查钥匙串和 accounts.enc。原文件已保留。")
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    OsRng.try_fill_bytes(&mut bytes).map_err(|_| invalid())?;
    Ok(bytes)
}

trait Keychain {
    fn master_key(&self, existing: bool) -> Result<Secret> where Self: Sized {
        master(self, existing)
    }
    fn get(&self, service: &str, id: &str) -> Result<Option<String>>;
    fn create(&self, value: &str) -> Result<()>;
    fn delete(&self, service: &str, id: &str) -> Result<()>;
}
struct System;
impl Keychain for System {
    fn master_key(&self, existing: bool) -> Result<Secret> {
        match option_env!("METERNEST_VAULT_HELPER_SHA256") {
            Some(hash) => parse_key(&crate::keychain_helper::read(existing, hash)?),
            // Developer builds without a signed bundle keep the native path.
            None => master(self, existing),
        }
    }
    fn get(&self, service: &str, id: &str) -> Result<Option<String>> {
        storage::keychain_read(service, id)
    }
    fn create(&self, value: &str) -> Result<()> {
        storage::add_master(value)
    }
    fn delete(&self, service: &str, id: &str) -> Result<()> {
        storage::keychain_remove(service, id)
    }
}

fn parse_key(raw: &str) -> Result<Secret> {
    let mut key = Zeroizing::new([0; 32]);
    if STANDARD.decode_slice(raw.as_bytes(), &mut *key).map_err(|_| invalid())? != 32 {
        return Err(invalid());
    }
    Ok(key)
}

fn master(chain: &impl Keychain, existing: bool) -> Result<Secret> {
    match chain.get(MASTER, KEY_ID)?.map(Zeroizing::new) {
        Some(raw) => parse_key(&raw),
        None if existing => Err(invalid()),
        None => {
            let key = Zeroizing::new(random()?);
            let encoded = Zeroizing::new(STANDARD.encode(&*key));
            chain.create(&encoded)?;
            let verified = chain.get(MASTER, KEY_ID)?.map(Zeroizing::new);
            if verified.as_deref() != Some(&*encoded) {
                return Err(invalid());
            }
            Ok(key)
        }
    }
}

fn cipher(key: &Secret) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &key[..]).map_err(|_| invalid())?,
    ))
}

fn encode(key: &Secret, entries: &Entries) -> Result<String> {
    let nonce = random::<12>()?;
    let mut payload = Zeroizing::new(serde_json::to_vec(entries).map_err(|_| invalid())?);
    cipher(key)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(HEADER),
            &mut *payload,
        )
        .map_err(|_| invalid())?;
    Ok(STANDARD.encode([HEADER, &nonce, &payload[..]].concat()))
}

fn decode(key: &Secret, raw: &[u8]) -> Result<Entries> {
    let mut bytes = Zeroizing::new(STANDARD.decode(raw).map_err(|_| invalid())?);
    if !bytes.starts_with(HEADER) || bytes.len() < HEADER.len() + 12 + 16 {
        return Err(invalid());
    }
    let (nonce, payload) = bytes[HEADER.len()..].split_at_mut(12);
    let plain = cipher(key)?
        .open_in_place(
            Nonce::try_assume_unique_for_key(nonce).map_err(|_| invalid())?,
            Aad::from(HEADER),
            payload,
        )
        .map_err(|_| invalid())?;
    serde_json::from_slice(plain).map_err(|_| invalid())
}

fn load(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o077 != 0 {
        return Err(invalid());
    }
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    Ok(Some(raw))
}

fn commit(path: &Path, key: &Secret, entries: &Entries) -> Result<()> {
    storage::write_private(path, &encode(key, entries)?)?;
    if decode(key, &load(path)?.ok_or_else(invalid)?)? != *entries {
        return Err(invalid());
    }
    File::open(path.parent().ok_or_else(invalid)?)?.sync_all()?;
    Ok(())
}

enum Action<'a> {
    Read,
    Write(&'a str),
    Remove,
}

fn access(service: &str, id: &str, action: Action<'_>) -> Result<Option<String>> {
    if id.is_empty()
        || !matches!(
            service,
            storage::VAULT_SERVICE
                | workbuddy::accounts::SERVICE
                | workbuddy::desktop_accounts::SERVICE
        )
    {
        return Err(invalid());
    }
    let mut cached = KEY.lock().map_err(|_| invalid())?;
    let dir = dirs::home_dir()
        .ok_or_else(invalid)?
        .join("Library/Application Support/MeterNest");
    transaction(&dir, &System, &mut cached, service, id, action)
}

fn transaction(
    dir: &Path,
    chain: &impl Keychain,
    cached: &mut Option<Secret>,
    service: &str,
    id: &str,
    action: Action<'_>,
) -> Result<Option<String>> {
    fs::create_dir_all(dir)?;
    let lock = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let meta = lock.metadata()?;
    if meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o022 != 0 {
        return Err(invalid());
    }
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let path = dir.join("accounts.enc");
    let raw = load(&path)?;
    let name = format!("{service}/{id}");
    let mut entries = match raw {
        Some(bytes) => {
            if let Some(key) = cached.as_ref() {
                decode(key, &bytes)?
            } else {
                let key = chain.master_key(true)?;
                let entries = decode(&key, &bytes)?;
                *cached = Some(key);
                entries
            }
        }
        None if cached.is_some() => return Err(invalid()),
        None => Entries::new(),
    };
    let migrating;
    let result = match action {
        Action::Read => {
            if let Some(value) = entries.get(&name) {
                return Ok(Some(value.clone()));
            }
            let Some(value) = chain.get(service, id)? else {
                return Ok(None);
            };
            migrating = true;
            entries.insert(name, value.clone());
            Some(value)
        }
        Action::Write(value) => {
            // If a refresh races startup, honor the old item’s access control first.
            migrating = !entries.contains_key(&name) && chain.get(service, id)?.is_some();
            entries.insert(name, value.to_owned());
            None
        }
        Action::Remove => {
            migrating = false;
            chain.delete(service, id)?;
            if entries.remove(&name).is_none() {
                return Ok(None);
            }
            None
        }
    };
    if let Some(key) = cached.as_ref() {
        commit(&path, key, &entries)?;
    } else {
        let key = chain.master_key(false)?;
        commit(&path, &key, &entries)?;
        *cached = Some(key);
    }
    if migrating && chain.delete(service, id).is_err() {
        eprintln!("MeterNest: 账号已加密保存，旧钥匙串记录未能移除。");
    }
    Ok(result)
}

pub fn read(service: &str, id: &str) -> Result<Option<String>> {
    access(service, id, Action::Read)
}
pub fn write(service: &str, id: &str, value: &str) -> Result<()> {
    access(service, id, Action::Write(value)).map(drop)
}
pub fn remove(service: &str, id: &str) -> Result<()> {
    access(service, id, Action::Remove).map(drop)
}

pub fn migrate(store: &crate::store::Store) {
    let path = store.codex_accounts_path();
    let wb = store.get("workBuddyAccounts");
    std::thread::spawn(move || {
        let mut jobs = Vec::new();
        if let Some(rows) = wb.as_object() {
            for (id, row) in rows {
                if row["browser_authorized"] == true {
                    jobs.push((workbuddy::accounts::SERVICE, id.clone()));
                }
                if row["desktop_saved"] == true {
                    jobs.push((workbuddy::desktop_accounts::SERVICE, id.clone()));
                }
            }
        }
        if path.exists() {
            if let Ok(rows) = crate::codex_accounts::saved_accounts(path) {
                for row in rows.as_array().into_iter().flatten() {
                    if let Some(id) = row["id"].as_str() {
                        jobs.push((storage::VAULT_SERVICE, id.to_owned()));
                    }
                }
            }
        }
        for (service, id) in jobs {
            if read(service, &id).is_err() {
                eprintln!("MeterNest: 部分账号迁移未完成，保留原记录，下次访问时重试。");
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Mock {
        items: RefCell<Entries>,
        denied: Cell<bool>,
        reads: Cell<usize>,
    }
    impl Keychain for Mock {
        fn get(&self, s: &str, id: &str) -> Result<Option<String>> {
            self.reads.set(self.reads.get() + 1);
            if self.denied.get() {
                return Err(invalid());
            }
            Ok(self.items.borrow().get(&format!("{s}/{id}")).cloned())
        }
        fn create(&self, value: &str) -> Result<()> {
            assert!(self
                .items
                .borrow_mut()
                .insert(format!("{MASTER}/{KEY_ID}"), value.into())
                .is_none());
            Ok(())
        }
        fn delete(&self, s: &str, id: &str) -> Result<()> {
            self.items.borrow_mut().remove(&format!("{s}/{id}"));
            Ok(())
        }
    }
    fn fixture(f: impl FnOnce(&Path, &Mock)) {
        let dir = std::env::temp_dir().join(format!("mn-enc-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        f(&dir, &Mock::default());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn migrating_multiple_accounts_and_reopening_uses_one_key() {
        fixture(|dir, chain| {
            let services = [
                storage::VAULT_SERVICE,
                workbuddy::accounts::SERVICE,
                workbuddy::desktop_accounts::SERVICE,
            ];
            let mut key = None;
            for service in services {
                for id in ["a", "b"] {
                    let entry = format!("{service}/{id}");
                    chain
                        .items
                        .borrow_mut()
                        .insert(entry.clone(), entry.clone());
                    assert_eq!(
                        transaction(dir, chain, &mut key, service, id, Action::Read).unwrap(),
                        Some(entry)
                    );
                }
            }
            assert_eq!(chain.items.borrow().len(), 1);
            let path = dir.join("accounts.enc");
            assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
            let data = STANDARD.decode(fs::read(path).unwrap()).unwrap();
            assert!(!data
                .windows(services[0].len())
                .any(|w| w == services[0].as_bytes()));
            let mut key = None;
            chain.reads.set(0);
            for service in services {
                for id in ["a", "b"] {
                    assert_eq!(
                        transaction(dir, chain, &mut key, service, id, Action::Read).unwrap(),
                        Some(format!("{service}/{id}"))
                    );
                }
            }
            assert_eq!(chain.reads.get(), 1);
            transaction(dir, chain, &mut key, services[0], "b", Action::Remove).unwrap();
            assert!(
                transaction(dir, chain, &mut key, services[0], "b", Action::Read)
                    .unwrap()
                    .is_none()
            );
            assert!(
                transaction(dir, chain, &mut key, services[1], "b", Action::Read)
                    .unwrap()
                    .is_some()
            );
        })
    }
    #[test]
    fn denied_access_and_corruption_preserve_old_records() {
        fixture(|dir, chain| {
            let old = "test/a".to_string();
            chain
                .items
                .borrow_mut()
                .insert(old.clone(), "example".into());
            chain.denied.set(true);
            assert!(transaction(dir, chain, &mut None, "test", "a", Action::Read).is_err());
            assert!(chain.items.borrow().contains_key(&old));
            chain.denied.set(false);
            transaction(dir, chain, &mut None, "test", "b", Action::Write("b")).unwrap();
            let path = dir.join("accounts.enc");
            let original = fs::read(&path).unwrap();
            fs::write(&path, &original[..original.len() - 4]).unwrap();
            assert!(transaction(dir, chain, &mut None, "test", "a", Action::Read).is_err());
            assert!(chain.items.borrow().contains_key(&old));
            fs::write(&path, &original).unwrap();
            chain
                .items
                .borrow_mut()
                .remove(&format!("{MASTER}/{KEY_ID}"));
            assert!(transaction(dir, chain, &mut None, "test", "b", Action::Write("new")).is_err());
            assert_eq!(fs::read(path).unwrap(), original);
            assert_eq!(chain.items.borrow().len(), 1);
        })
    }
    #[test]
    fn failed_commit_and_retry_do_not_destroy_the_source() {
        fixture(|dir, chain| {
            chain
                .items
                .borrow_mut()
                .insert("test/a".into(), "old".into());
            let mut key = None;
            std::os::unix::fs::symlink("missing", dir.join("accounts.enc")).unwrap();
            assert!(transaction(dir, chain, &mut key, "test", "a", Action::Read).is_err());
            assert!(chain.items.borrow().contains_key("test/a"));
            fs::remove_file(dir.join("accounts.enc")).unwrap();
            assert_eq!(
                transaction(dir, chain, &mut key, "test", "a", Action::Read)
                    .unwrap()
                    .as_deref(),
                Some("old")
            );
            transaction(dir, chain, &mut key, "test", "a", Action::Write("updated")).unwrap();
            chain
                .items
                .borrow_mut()
                .insert("test/a".into(), "stale".into());
            assert_eq!(
                transaction(dir, chain, &mut None, "test", "a", Action::Read)
                    .unwrap()
                    .as_deref(),
                Some("updated")
            );
        });
    }

    #[test]
    fn fresh_nonce_and_authenticated_payload() {
        let key = Zeroizing::new([7; 32]);
        let entries = Entries::from([("service/id".into(), "value".into())]);
        let first = encode(&key, &entries).unwrap();
        assert_ne!(first, encode(&key, &entries).unwrap());
        let mut bytes = STANDARD.decode(first).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        assert!(decode(&key, STANDARD.encode(bytes).as_bytes()).is_err());
    }
}
