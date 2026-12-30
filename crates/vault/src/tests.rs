//! The test double returns only a synthetic handle into an in-memory table.
//! It is private to unit tests and does not implement an encryption algorithm.
use super::*;
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
};

const SLOT:Slot = Slot::NovelAi;
const EXAMPLE:&str = "fixture-alpha-123";
const LATER:&str = "fixture-beta-456";

#[derive(Default)]
struct Mock {
    values: Mutex<HashMap<Vec<u8>,Zeroizing<Vec<u8>>>>,
    reads: AtomicUsize,
    fail_save: AtomicBool,
    fail_read: AtomicBool,
    wrong_read: AtomicBool,
}

impl Platform for Arc<Mock> {
    fn seal(&self,_:Slot,input:&[u8]) -> Result<Vec<u8>,()> {
        if self.fail_save.load(Relaxed) {return Err(());}
        let mut table = self.values.lock().unwrap();
        let handle = (table.len() as u64+1).to_le_bytes().to_vec();
        table.insert(handle.clone(),Zeroizing::new(input.to_vec()));
        Ok(handle)
    }
    fn unseal(&self,_:Slot,blob:&[u8]) -> Result<Zeroizing<Vec<u8>>,()> {
        self.reads.fetch_add(1,Relaxed);
        if self.fail_read.load(Relaxed) {return Err(());}
        if self.wrong_read.load(Relaxed) {return Ok(Zeroizing::new(vec![0;9]));}
        self.values.lock().unwrap().get(blob).cloned().ok_or(())
    }
    fn forget(&self,_:Slot) -> Result<(),()> {
        self.values.lock().unwrap().clear();
        Ok(())
    }
}

fn fixture() -> (tempfile::TempDir,PathBuf,Arc<Mock>,Vault) {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("synthetic");
    let platform = Arc::new(Mock::default());
    let vault = Vault::bind(root.clone(),platform.clone());
    (parent,root,platform,vault)
}

fn token(s:&str) -> Token {Token::new(Zeroizing::new(s.to_string())).unwrap()}

#[test]
fn input_is_bounded_before_it_can_reach_the_platform() {
    assert!(token("  abc-123  ").expose()=="abc-123");
    assert!(token(&"a".repeat(MAX_TOKEN)).expose().len()==MAX_TOKEN);
    for value in ["", "   ", "internal space", "utf8字", "header\nvalue", "text\x7f"] {
        let error = Token::new(Zeroizing::new(value.to_owned())).err().unwrap();
        assert_eq!(error,INVALID);
    }
    assert!(Token::new(Zeroizing::new("x".repeat(MAX_TOKEN+1))).is_err());
}

#[test]
fn disabled_and_relative_targets_never_fall_back_to_preferences() {
    for v in [Vault::default(),Vault::bind(PathBuf::from("relative"),Arc::new(Mock::default()))] {
        assert!(!v.available());
        assert!(v.has(SLOT).is_err());
        assert!(v.load(SLOT).is_err());
        assert!(v.save(SLOT,&token(EXAMPLE)).is_err());
        assert!(v.remove(SLOT).is_err());
    }
}

#[test]
fn status_does_not_open_credentials_and_replacement_is_durable_across_handles() {
    let (_dir,root,platform,vault) = fixture();
    assert!(vault.available());
    assert!(!vault.has(SLOT).unwrap());
    assert!(vault.load(SLOT).unwrap().is_none());
    assert!(!root.exists());
    vault.save(SLOT,&token(EXAMPLE)).unwrap();
    let n = platform.reads.load(Relaxed);
    assert!(vault.has(SLOT).unwrap());
    assert_eq!(platform.reads.load(Relaxed),n);
    let reopened = Vault::bind(root.clone(),platform.clone());
    assert!(reopened.load(SLOT).unwrap().unwrap().expose()==EXAMPLE);
    vault.save(SLOT,&token(LATER)).unwrap();
    assert!(reopened.load(SLOT).unwrap().unwrap().expose()==LATER);
    assert_eq!(fs::read_dir(&root).unwrap().count(),1);
    let bytes = fs::read(root.join(SLOT.filename())).unwrap();
    for s in [EXAMPLE,LATER] {
        assert!(!bytes.windows(s.len()).any(|w|w==s.as_bytes()));
    }
    reopened.remove(SLOT).unwrap();
    vault.remove(SLOT).unwrap();
    assert!(!vault.has(SLOT).unwrap());
    assert!(platform.values.lock().unwrap().is_empty());
}

#[test]
fn provider_failure_including_failed_verification_preserves_the_prior_record() {
    let (_dir,root,platform,vault) = fixture();
    vault.save(SLOT,&token(EXAMPLE)).unwrap();
    let file = root.join(SLOT.filename());
    let old = fs::read(&file).unwrap();
    for flag in [&platform.fail_save,&platform.fail_read,&platform.wrong_read] {
        flag.store(true,Relaxed);
        let error = vault.save(SLOT,&token(LATER)).unwrap_err();
        assert_eq!(error,SAVE_FAILED);
        assert_eq!(fs::read(&file).unwrap(),old);
        flag.store(false,Relaxed);
        assert!(vault.load(SLOT).unwrap().unwrap().expose()==EXAMPLE);
    }
}

#[test]
fn malformed_files_are_rejected_without_reading_a_key_or_removing_a_file() {
    let (_dir,root,platform,vault) = fixture();
    fs::create_dir(&root).unwrap();
    let file = root.join(SLOT.filename());
    for bad in [vec![],vec![1;7],b"MDV\x01\x02other".to_vec(),vec![0;MAX_BLOB+1]] {
        fs::write(&file,&bad).unwrap();
        assert!(vault.has(SLOT).is_err());
        assert!(vault.load(SLOT).is_err());
        assert!(vault.save(SLOT,&token(EXAMPLE)).is_err());
        assert_eq!(fs::read(&file).unwrap(),bad);
    }
    assert_eq!(platform.reads.load(Relaxed),0);
    vault.remove(SLOT).unwrap();
    assert!(!file.exists());
}

#[test]
fn cloned_handles_cannot_interleave_verification_and_replacement() {
    let (_dir,root,_platform,vault) = fixture();
    std::thread::scope(|threads| {
        for value in [EXAMPLE,LATER,EXAMPLE,LATER] {
            let handle = vault.clone();
            threads.spawn(move || {
                handle.save(SLOT,&token(value)).unwrap();
                let read = handle.load(SLOT).unwrap().unwrap();
                assert!([EXAMPLE,LATER].contains(&read.expose()));
            });
        }
    });
    assert_eq!(fs::read_dir(root).unwrap().count(),1);
}

#[cfg(unix)]
#[test]
fn redirected_roots_and_records_do_not_touch_the_target() {
    use std::os::unix::fs::symlink;
    let (dir,root,_platform,vault) = fixture();
    let other = dir.path().join("other");
    fs::create_dir(&other).unwrap();
    symlink(&other,&root).unwrap();
    assert!(vault.save(SLOT,&token(EXAMPLE)).is_err());
    assert_eq!(fs::read_dir(&other).unwrap().count(),0);
    fs::remove_file(&root).unwrap();
    fs::create_dir(&root).unwrap();
    let text = other.join("unrelated");
    fs::write(&text,b"keep").unwrap();
    symlink(&text,root.join(SLOT.filename())).unwrap();
    assert!(vault.load(SLOT).is_err());
    assert!(vault.save(SLOT,&token(EXAMPLE)).is_err());
    assert!(vault.remove(SLOT).is_err());
    assert_eq!(fs::read(text).unwrap(),b"keep");
}

#[cfg(windows)]
#[test]
fn windows_runner_round_trips_only_a_synthetic_account_record() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("synthetic-dpapi");
    let vault = Vault::windows(root.clone());
    vault.save(SLOT,&token(EXAMPLE)).unwrap();
    let packet = fs::read(root.join(SLOT.filename())).unwrap();
    assert!(!packet.windows(EXAMPLE.len()).any(|part|part==EXAMPLE.as_bytes()));
    assert!(vault.load(SLOT).unwrap().unwrap().expose()==EXAMPLE);
    vault.remove(SLOT).unwrap();
    assert!(!vault.has(SLOT).unwrap());
}
