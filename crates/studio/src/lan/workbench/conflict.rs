//! Exercise the real UI mailbox without sockets. The conflict pixels include
//! low-bit, fully transparent RGB so a flattened preview cannot satisfy it.
use super::*;
use mousedraw_canvas::{Brush, Depth, InkPoint, StrokeSpec, Tool};

const LOCAL: [u16; 4] = [471, 31191, 60001, 0];
const REMOTE: [u16; 4] = [3, 909, 119, 65535];

fn pixels(c: [u16; 4]) -> Document {
    let mut doc = Document::new(128, 96, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(4, 8, 128)[0] = c;
    doc
}

fn peer(serial: u64, c: [u16; 4]) -> Visible {
    Visible { doc: Arc::new(pixels(c)), epoch: 0, serial }
}

fn pending() -> (Desk, Session, SyncSender<Reply>) {
    pending_with(Desk::new(Default::default(), false, None))
}

fn pending_with(desk: Desk) -> (Desk, Session, SyncSender<Reply>) {
    let (mut d, mut s, _commands) = pressure::session_with(desk);
    d.gallery.open = false;
    d.editor = Editor::new(pixels(LOCAL));
    d.editor.mark_dirty();
    s.baseline = Some((d.editor.revision(), Arc::new(d.editor.doc().clone())));
    let (tx, rx) = mpsc::sync_channel(MAX_REPLIES);
    s.replies = rx;
    let prior = s.inbox.lock().unwrap().publish(peer(1, REMOTE), Some(Box::new(pixels(LOCAL))));
    assert!(prior.is_none());
    (d, s, tx)
}

fn retained(d: &mut Desk) -> u64 {
    let mut originals = d.projects.tabs.iter().filter(|tab| tab.file.title == ORIGINAL);
    let original = originals.next().expect("missing original");
    assert!(originals.next().is_none());
    assert!(original.file.path.is_none() && original.file.source.is_none());
    assert!(original.file.base.is_none() && original.dirty());
    let key = original.file.key;
    assert_eq!(d.project_editor(key).unwrap().doc().current_plane().pixel(4, 8), LOCAL);
    key
}

#[test]
fn saturated_reply_batch_and_admission_refusal_preserve_the_fork_across_coalescing() {
    let (mut d, s, tx) = pending();
    let key = d.projects.current.key;
    for _ in 0..MAX_REPLIES {
        assert!(tx.try_send(Reply::Hint(String::new())).is_ok());
    }
    assert!(matches!(tx.try_send(Reply::Hint(String::new())), Err(TrySendError::Full(_))));
    let mut slot = s.inbox.lock().unwrap();
    assert!(slot.collect(|| false).is_none());
    assert_eq!(slot.latest.as_ref().unwrap().serial, 1);
    let latest = [71, 3001, 1, 65535];
    assert_eq!(slot.publish(peer(2, latest), None).unwrap().serial, 1);
    assert!(slot.original.is_some());
    drop(slot);
    d.open_generated(pixels([3; 4]), "unrelated".into());
    let unrelated = d.projects.current.key;
    d.lan.session = Some(s);
    d.tick_lan();
    assert_eq!(d.projects.current.key, unrelated);
    assert_eq!(d.lan.session.as_ref().unwrap().seen, 2);
    assert_eq!(d.project_editor(key).unwrap().doc().current_plane().pixel(4, 8), latest);
    d.end_sharing();
    retained(&mut d);
}

#[test]
fn draft_on_another_tab_survives_disconnect_and_a_distinct_file_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, s, _tx) = pending_with(Desk::new(dir.path().to_owned(), true, None));
    let ctx = mousedraw_workset::Context::standalone();
    let existing = d.projects.root.join(format!("{ORIGINAL}.mds"));
    std::fs::create_dir_all(&d.projects.root).unwrap();
    mousedraw_mds::checkpoint(&existing, &pixels([907; 4]), None, 1, &ctx).unwrap();
    let before = std::fs::read(&existing).unwrap();
    let shared = d.projects.current.key;
    d.open_generated(pixels([111; 4]), "foreground".into());
    let front = d.projects.current.key;
    d.typography_example();
    assert!(d.pending_canvas_draft().is_some());
    d.lan.session = Some(s);
    d.tick_lan();
    d.end_sharing();
    assert_eq!(d.projects.current.key, front);
    assert!(d.pending_canvas_draft().is_some());
    assert_eq!(d.editor.doc().current_plane().pixel(4, 8), [111; 4]);
    assert_eq!(d.project_editor(shared).unwrap().doc().current_plane().pixel(4, 8), REMOTE);
    let copy = retained(&mut d);
    let started = Instant::now();
    let path = loop {
        let tab = d.projects.tabs.iter().find(|t| t.file.key == copy).unwrap();
        if let Some(path) = &tab.file.path {
            assert!(!tab.dirty());
            break path.clone();
        }
        assert!(tab.file.io.writing(), "{:?}", tab.file.io.warning());
        assert!(started.elapsed() < Duration::from_secs(10));
        d.tick_projects();
        std::thread::sleep(Duration::from_millis(3));
    };
    assert_ne!(path, existing);
    assert_eq!(std::fs::read(existing).unwrap(), before);
    let (restored, _) = mousedraw_mds::load(path, &ctx).unwrap();
    assert_eq!(mousedraw_delta::digest(&restored).unwrap(),
        mousedraw_delta::digest(&pixels(LOCAL)).unwrap());
    assert_eq!(d.projects.current.key, front);
    assert!(d.pending_canvas_draft().is_some());
}

#[test]
fn an_active_shared_stroke_blocks_the_replacement_but_not_the_backup() {
    let (mut d, mut s, _tx) = pending();
    let key = d.projects.current.key;
    let spec = StrokeSpec {
        brush: Brush { size: 6., hardness: 1., stabilization: 0., ..Brush::default() },
        tool: Tool::Brush, color: [42, 781, 118, 65535], seed: 12,
    };
    assert!(d.editor.begin(spec));
    d.editor.push(InkPoint::new(10., 53., 1., 100));
    d.receive_lan(&mut s).unwrap();
    assert_eq!(s.seen, 0);
    assert!(s.received.is_some() && d.editor.drawing());
    assert_eq!(key, d.projects.current.key);
    d.lan.session = Some(s);
    d.end_sharing();
    d.editor.push(InkPoint::new(90., 53., 1., 5100));
    assert!(d.editor.end());
    assert_ne!(d.editor.doc().current_plane().pixel(30, 53)[3], 0);
    assert_eq!(d.editor.doc().current_plane().pixel(4, 8), LOCAL);
    retained(&mut d);
}

#[test]
fn stopping_before_delivery_keeps_both_local_tabs_and_never_adopts_a_late_peer() {
    for disconnect in [false, true] {
        let (mut d, s, tx) = pending();
        let key = d.projects.current.key;
        d.lan.session = Some(s);
        if disconnect {
            drop(tx);
            d.tick_lan();
        } else {
            d.end_sharing();
        }
        assert!(!d.lan.active());
        assert_eq!(d.projects.current.key, key);
        assert_eq!(d.editor.doc().current_plane().pixel(4, 8), LOCAL);
        assert_ne!(retained(&mut d), key);
        d.end_sharing();
        assert_eq!(d.projects.tabs.len(), 1);
    }
}

#[test]
fn conflict_resolution_does_not_steal_a_tab_switch_already_requested() {
    let (mut d, s, _tx) = pending();
    let key = d.projects.current.key;
    d.open_generated_background(pixels([7; 4]), "chosen".into());
    let chosen = d.projects.tabs[0].file.key;
    d.choose_tab(chosen);
    assert!(d.projects.awaiting_open());
    d.lan.session = Some(s);
    d.tick_lan();
    assert_eq!(d.projects.current.key, key);
    assert!(d.projects.awaiting_open());
    retained(&mut d);
    d.end_sharing();
    d.tick_projects();
    assert_eq!(d.projects.current.key, chosen);
    assert_eq!(d.editor.doc().current_plane().pixel(4, 8), [7; 4]);
}
