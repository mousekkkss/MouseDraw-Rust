//! Device-only credential storage. Clone the lightweight handle into an
//! application worker; no platform or filesystem operation runs at creation.
//! Each store is serialized, including reads and explicit erasure.
#![deny(unsafe_op_in_unsafe_fn)]

use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

#[cfg(target_os = "android")]
mod android;
#[cfg(windows)]
mod windows;
#[cfg(test)]
mod tests;

const MAX_TOKEN: usize = 8192;
const MAX_BLOB: usize = 64 * 1024;
const HEADER: &[u8] = b"MDV\x01";
const NO_STORE: &str = "此环境无法使用系统凭据保护，未保存密钥";
const INVALID: &str = "密钥应为 1 到 8192 个可见的 ASCII 字符，不含空格";
const BLOCKED: &str = "设备凭据目录不可用，未修改已有文件";
const CORRUPT: &str = "凭据文件损坏或版本不匹配，请清除后重新保存";
const LOCKED: &str = "系统无法解开此凭据，请检查设备状态或重新输入密钥";
const SAVE_FAILED: &str = "系统未能安全保存密钥，原文件保持不变";
const ERASE_FAILED: &str = "未能完全移除设备凭据，请稍后重试";

/// Fixed destinations. Service endpoints, project data and user-provided
/// names cannot select a file, keystore alias or another provider's token.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    NovelAi,
}

impl Slot {
    fn id(self) -> u8 {
        match self { Self::NovelAi => 1 }
    }

    fn filename(self) -> &'static str {
        match self { Self::NovelAi => "service-1.bin" }
    }

    fn purpose(self) -> &'static [u8] {
        match self { Self::NovelAi => b"MouseDraw-Rust\0Credential\0v1\0NovelAI\0" }
    }
}

/// Intentionally has no formatting, cloning, or serialization support.
/// Borrow the clear value only for the immediate authenticated request.
pub struct Token(Zeroizing<String>);

impl Token {
    pub fn new(value: Zeroizing<String>) -> Result<Self,String> {
        let trimmed = value.trim();
        if !valid(trimmed.as_bytes()) {
            return Err(INVALID.into());
        }
        if trimmed.len() == value.len() {
            Ok(Self(value))
        } else {
            Ok(Self(Zeroizing::new(trimmed.to_owned())))
        }
    }

    pub fn expose(&self) -> &str { self.0.as_str() }
}

fn valid(value: &[u8]) -> bool {
    (1..=MAX_TOKEN).contains(&value.len()) && value.iter().all(u8::is_ascii_graphic)
}

/// Only the system providers below are constructible in shipped binaries.
trait Platform: Send {
    fn seal(&self, slot: Slot, input: &[u8]) -> Result<Vec<u8>,()>;
    fn unseal(&self, slot: Slot, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>,()>;
    fn forget(&self, slot: Slot) -> Result<(),()>;
}

struct Store {
    root: PathBuf,
    provider: Box<dyn Platform>,
}

#[derive(Clone,Default)]
pub struct Vault(Option<Arc<Mutex<Store>>>);

impl Vault {
    #[cfg(any(windows, target_os = "android", test))]
    fn bind(root: PathBuf, provider: impl Platform + 'static) -> Self {
        if !root.is_absolute() {return Self::default();}
        Self(Some(Arc::new(Mutex::new(Store { root, provider: Box::new(provider) }))))
    }

    #[cfg(windows)]
    pub fn windows(root: PathBuf) -> Self {
        Self::bind(root,windows::Dpapi)
    }

    #[cfg(target_os = "android")]
    pub fn android(root: PathBuf, vm: jni::JavaVM, bridge: jni::objects::GlobalRef) -> Self {
        Self::bind(root,android::Keystore {vm,bridge})
    }

    /// Indicates the presence of a platform binding. A locked or invalid
    /// keystore can still reject a later operation.
    pub fn available(&self) -> bool {self.0.is_some()}

    fn store(&self) -> Result<MutexGuard<'_,Store>,String> {
        self.0.as_ref().ok_or(NO_STORE)?.lock().map_err(|_| NO_STORE.into())
    }

    /// Check the encrypted record only. Opening a panel must not decrypt
    /// credentials or trigger any authenticated service request.
    pub fn has(&self, slot: Slot) -> Result<bool,String> {
        Ok(self.store()?.read_record(slot)?.is_some())
    }

    pub fn load(&self, slot: Slot) -> Result<Option<Token>,String> {
        let store = self.store()?;
        let Some(record) = store.read_record(slot)? else { return Ok(None); };
        let blob = &record[HEADER.len()+1..];
        let clear = store.provider.unseal(slot,blob).map_err(|_| LOCKED)?;
        let data = clear.strip_prefix(slot.purpose()).filter(|v|valid(v)).ok_or(CORRUPT)?;
        let token = std::str::from_utf8(data).map_err(|_| CORRUPT)?;
        Ok(Some(Token(Zeroizing::new(token.to_owned()))))
    }

    pub fn save(&self, slot: Slot, token: &Token) -> Result<(),String> {
        let store = self.store()?;
        // Refuse links, unrelated files and unsupported format versions.
        drop(store.read_record(slot)?);
        let mut input = Zeroizing::new(Vec::with_capacity(slot.purpose().len() + token.0.len()));
        input.extend_from_slice(slot.purpose());
        input.extend_from_slice(token.expose().as_bytes());
        let blob = store.provider.seal(slot,&input).map_err(|_| SAVE_FAILED)?;
        if blob.is_empty() || blob.len() > MAX_BLOB - HEADER.len() - 1 {
            return Err(SAVE_FAILED.into());
        }
        // Check system-provider round trip before touching the old file.
        let verified = store.provider.unseal(slot,&blob).map_err(|_| SAVE_FAILED)?;
        if verified.as_slice() != input.as_slice() {return Err(SAVE_FAILED.into());}
        drop(verified);
        drop(input);
        store.ensure_directory()?;
        let mut temp = NamedTempFile::new_in(&store.root).map_err(|_| SAVE_FAILED)?;
        temp.write_all(HEADER)
            .and_then(|()|temp.write_all(&[slot.id()]))
            .and_then(|()|temp.write_all(&blob))
            .and_then(|()|temp.as_file().sync_all())
            .map_err(|_| SAVE_FAILED)?;
        drop(temp.persist(store.root.join(slot.filename())).map_err(|_| SAVE_FAILED)?);
        store.sync_directory();
        Ok(())
    }

    /// Explicit recovery after corruption is possible even if decryption
    /// is unavailable. No removal runs merely because a read failed.
    pub fn remove(&self, slot: Slot) -> Result<(),String> {
        let store = self.store()?;
        let path = store.root.join(slot.filename());
        if store.directory_exists()? && regular_file(&path)?.is_some() {
            fs::remove_file(path).map_err(|_| ERASE_FAILED)?;
            store.sync_directory();
        }
        store.provider.forget(slot).map_err(|_| ERASE_FAILED.into())
    }
}

fn metadata(path: &Path) -> Result<Option<Metadata>,String> {
    match fs::symlink_metadata(path) {
        Ok(m) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                // FILE_ATTRIBUTE_REPARSE_POINT includes junctions.
                if m.file_attributes() & 0x400 != 0 {return Err(BLOCKED.into());}
            }
            if m.file_type().is_symlink() {return Err(BLOCKED.into());}
            Ok(Some(m))
        }
        Err(e) if e.kind()==io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(BLOCKED.into()),
    }
}

fn regular_file(path: &Path) -> Result<Option<Metadata>,String> {
    let info = metadata(path)?;
    if info.as_ref().is_some_and(|m|!m.is_file()) {return Err(BLOCKED.into());}
    Ok(info)
}

impl Store {
    fn directory_exists(&self) -> Result<bool,String> {
        match metadata(&self.root)? {
            Some(m) if m.is_dir() => Ok(true),
            None => Ok(false),
            Some(_) => Err(BLOCKED.into()),
        }
    }

    fn ensure_directory(&self) -> Result<(),String> {
        if !self.directory_exists()? {
            let mut options = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                options.mode(0o700);
            }
            #[cfg(not(unix))]
            options.recursive(false);
            if let Err(e) = options.create(&self.root)
                && e.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(BLOCKED.into());
            }
            if !self.directory_exists()? {return Err(BLOCKED.into());}
        }
        Ok(())
    }

    fn read_record(&self, slot: Slot) -> Result<Option<Vec<u8>>,String> {
        if !self.directory_exists()? {return Ok(None);}
        let path = self.root.join(slot.filename());
        let Some(info) = regular_file(&path)? else {return Ok(None);};
        if info.len()>MAX_BLOB as u64 {return Err(CORRUPT.into());}
        let mut bytes = Vec::with_capacity(info.len() as usize);
        File::open(path).map_err(|_| BLOCKED)?
            .take((MAX_BLOB+1) as u64)
            .read_to_end(&mut bytes).map_err(|_| BLOCKED)?;
        if bytes.len()>MAX_BLOB || bytes.len()<=HEADER.len()+1
            || !bytes.starts_with(HEADER) || bytes[HEADER.len()] != slot.id()
        {
            return Err(CORRUPT.into());
        }
        Ok(Some(bytes))
    }

    fn sync_directory(&self) {
        // A successful rename is the commit point. After it, a platform
        // lacking directory fsync must not be reported as a rolled-back save.
        #[cfg(unix)]
        if let Ok(dir) = File::open(&self.root) {
            let _ = dir.sync_all();
        }
    }
}
