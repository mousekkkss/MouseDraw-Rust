use super::*;
use crate::Desk;
use serde_json::json;

fn fresh()->State{
    let desk=Desk::new(PathBuf::new(),false,None);
    desk.preference_state(desk.tool,desk.color,desk.background)
}
fn record(rgb:[u8;3])->Vec<u8>{
    let mut s=fresh();
    s.color=rgb;
    s.controls.peak=0.82;
    serde_json::to_vec(&s).unwrap()
}
fn files(dir:&Path)->Vec<PathBuf>{
    fs::read_dir(dir).unwrap().map(|e|e.unwrap().path())
        .filter(|p|p.file_name().unwrap().to_string_lossy().starts_with("preferences.damaged-")).collect()
}

#[test]
fn valid_groups_survive_broken_siblings_and_bad_bytes_are_preserved_before_replacement(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("preferences.json");
    let good=record([14,37,3]);
    let mut value:Value=serde_json::from_slice(&good).unwrap();
    value["color"]=json!([35,116,124]);
    value["controls"]=json!("not a pressure profile");
    value["project"]["delay"]=json!(1225);
    let untrusted=folder.path().join("untrusted");
    value["project"]["root"]=json!(untrusted);
    let bad=serde_json::to_vec(&value).unwrap();
    fs::write(path.with_extension("previous.json"),&good).unwrap();
    fs::write(&path,&bad).unwrap();
    {
        let mut d=Desk::new(folder.path().to_owned(),false,None);
        assert!(d.preferences.recovery_notice().is_some());
        assert_eq!(d.color,[35,116,124]);
        assert_eq!(d.controls.peak,0.82);
        assert_eq!(d.projects.delay_ms,1225);
        assert_ne!(d.projects.root,untrusted);
        assert_eq!(fs::read(&path).unwrap(),bad);
        d.rulers=true;
        d.save_preferences(true);
    }
    let archived=files(folder.path());
    assert_eq!(archived.len(),1);
    assert_eq!(fs::read(&archived[0]).unwrap(),bad);
    assert_eq!(fs::read(path.with_extension("previous.json")).unwrap(),good);
    let d=Desk::new(folder.path().to_owned(),false,None);
    assert!(d.preferences.recovery_notice().is_none());
    assert!(d.rulers);
    assert_eq!(d.color,[35,116,124]);
    assert_eq!(d.controls.peak,0.82);
    assert!(!untrusted.exists());
}

#[test]
fn truncated_input_uses_only_a_valid_previous_version_and_never_overwrites_an_archive(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("preferences.json");
    let bad=b"{\"color\":[3,4,";
    fs::write(&path,bad).unwrap();
    fs::write(path.with_extension("previous.json"),record([9,12,233])).unwrap();
    let opened=open(path.clone());
    assert!(opened.note.is_some());
    assert!(opened.groups.is_none());
    assert_eq!(opened.state.unwrap().color,[9,12,233]);
    let mut store=opened.store.unwrap();
    let archive=path.with_extension(format!("damaged-{:x}.json",Sha256::digest(bad)));
    fs::write(&archive,b"collision").unwrap();
    assert!(store.save(record([24;3])).is_err());
    assert_eq!(fs::read(&archive).unwrap(),b"collision");
    assert_eq!(fs::read(&path).unwrap(),bad);
}

#[test]
fn unchanged_input_avoids_writes_and_stale_windows_cannot_win_the_save_race(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("preferences.json");
    let old=record([33,55,77]);
    fs::write(&path,&old).unwrap();
    let mut a=open(path.clone()).store.unwrap();
    let mut b=open(path.clone()).store.unwrap();
    a.save(old.clone()).unwrap();
    assert!(!path.with_extension("previous.json").exists());
    a.save(record([55;3])).unwrap();
    let newest=record([7;3]);
    a.save(newest.clone()).unwrap();
    assert!(b.save(record([11;3])).is_err());
    assert_eq!(fs::read(&path).unwrap(),newest);
    assert_eq!(fs::read(path.with_extension("previous.json")).unwrap(),old);
}

#[test]
fn oversize_input_is_not_replaced_with_defaults(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("preferences.json");
    File::create(&path).unwrap().set_len(LIMIT+1).unwrap();
    let opened=open(path.clone());
    assert!(opened.store.is_none());
    assert!(opened.note.is_some());
    assert!(opened.groups.is_none());
    assert_eq!(fs::metadata(path).unwrap().len(),LIMIT+1);
}

#[cfg(unix)]
#[test]
fn links_are_never_treated_as_device_settings_or_safe_backups(){
    let folder=tempfile::tempdir().unwrap();
    let target=folder.path().join("another.json");
    let data=record([4,5,6]);
    fs::write(&target,&data).unwrap();
    let path=folder.path().join("preferences.json");
    std::os::unix::fs::symlink(&target,&path).unwrap();
    assert!(open(path).store.is_none());
    let new=folder.path().join("other.json");
    let mut store=open(new.clone()).store.unwrap();
    std::os::unix::fs::symlink(&target,new.with_extension("previous.json")).unwrap();
    assert!(store.save(record([21;3])).is_err());
    assert_eq!(fs::read(&target).unwrap(),data);
    assert!(!new.exists());
}
