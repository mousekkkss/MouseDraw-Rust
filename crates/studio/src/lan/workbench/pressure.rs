//! Deterministic reserve failures and command backpressure. No transport,
//! listener, device, or logged session identifier is needed for these tests.
use super::*;
use mousedraw_canvas::{Brush, Depth, InkPoint, StrokeSpec, Tool};
use mousedraw_coop::DEFAULT_BUDGET;
use std::path::PathBuf;

fn session() -> (Desk, Session, Receiver<Cmd>) {
    session_with(Desk::new(PathBuf::new(), false, None))
}

pub(super) fn session_with(mut d: Desk) -> (Desk, Session, Receiver<Cmd>) {
    d.editor = Editor::new(Document::new(128, 96, Depth::Sixteen).unwrap());
    d.keep_current();
    d.paint.sharing = true;
    let (cmd, read) = mpsc::sync_channel(1);
    let s = Session {
        host: true,
        policy_order: Default::default(),
        key: Some(d.projects.current.key),
        cmd,
        replies: mpsc::sync_channel(1).1,
        stop: Arc::default(),
        inbox: Inbox::default(),
        received: None,
        status: Arc::default(),
        seen: 0,
        epoch: 0,
        baseline: Some((0, Arc::new(d.editor.doc().clone()))),
        waiting: None,
        uncaptured: false,
        retry_display: false,
        last_touch: None,
        in_contact: false,
    };
    (d, s, read)
}

fn draw(d: &mut Desk, y: u32, capture: fn(&Editor) -> Option<(u64, Document)>) {
    let spec = StrokeSpec {
        brush: Brush { size: 6., hardness: 1., stabilization: 0., ..Brush::default() },
        tool: Tool::Brush,
        color: [129, 1337, 57123, 65535],
        seed: u64::from(y),
    };
    let points = vec![
        InkPoint::new(8., y as f32, 1., 100),
        InkPoint::new(80., y as f32, 1., 5100),
    ];
    assert!(d.editor.begin(spec.clone()));
    for &p in &points { d.editor.push(p); }
    assert!(d.editor.end());
    assert_ne!(d.editor.doc().current_plane().pixel(30, y)[3], 0);
    d.paint.record_lan(&d.editor, spec, points, None, capture);
}

fn edit(rx: &Receiver<Cmd>) -> Box<Local> {
    let Cmd::Edit(op) = rx.try_recv().unwrap() else { panic!("expected a committed edit") };
    op
}

#[test]
fn backpressure_keeps_shared_endpoints_and_all_pixels_through_history() {
    let (mut d, mut s, rx) = session();
    let original = s.baseline.as_ref().unwrap().1.clone();
    for y in [12, 32, 52] {
        draw(&mut d, y, Editor::try_snapshot);
        d.submit_session(&mut s, |_| panic!("snapshot already captured"));
    }
    let first = edit(&rx);
    let last = s.waiting.as_ref().unwrap();
    assert!(Arc::ptr_eq(&first.before, &original));
    assert!(Arc::ptr_eq(&first.doc, &last.before));
    assert!(Arc::ptr_eq(&last.doc, &s.baseline.as_ref().unwrap().1));
    assert_eq!((first.epoch, last.epoch), (1, 3));
    assert!(first.stroke.is_some() && last.stroke.is_none());
    assert!(s.action(Cmd::Step(false)).is_err());
    s.flush();
    let last = edit(&rx);
    let mut h = Authority::with_shared_context(9, 1, original, DEFAULT_BUDGET,
        mousedraw_workset::Context::standalone()).unwrap();
    h.mark_shared(&first.before, first.doc, first.stroke).unwrap();
    h.mark_shared(&last.before, last.doc, last.stroke).unwrap();
    assert_eq!(mousedraw_delta::digest(h.doc()).unwrap(), mousedraw_delta::digest(d.editor.doc()).unwrap());
    let mut history = history::History::default();
    history.record(&last.before, h.doc(), DEFAULT_BUDGET).unwrap();
    let (reverted, redo) = history.target(h.doc(), false, DEFAULT_BUDGET).unwrap();
    assert_eq!(mousedraw_delta::digest(&reverted).unwrap(), mousedraw_delta::digest(&last.before).unwrap());
    history.applied(false, redo);
    let (restored, _) = history.target(&reverted, true, DEFAULT_BUDGET).unwrap();
    assert_eq!(mousedraw_delta::digest(&restored).unwrap(), mousedraw_delta::digest(h.doc()).unwrap());
}

#[test]
fn missed_replay_followed_by_a_good_stroke_becomes_one_complete_delta() {
    let (mut d, mut s, rx) = session();
    draw(&mut d, 12, |_| None);
    assert!(d.paint.recorded.is_empty());
    draw(&mut d, 32, Editor::try_snapshot);
    assert_eq!(d.paint.recorded.len(), 1);
    d.submit_session(&mut s, |_| panic!("last stroke already captured"));
    let op = edit(&rx);
    assert!(op.stroke.is_none());
    assert_eq!(op.epoch, 1);
    assert_eq!(s.baseline.as_ref().unwrap().0, d.editor.revision());
    assert!(op.before.current_plane().is_empty());
    for y in [12, 32] { assert_ne!(op.doc.current_plane().pixel(30, y)[3], 0); }
    assert!(rx.try_recv().is_err());
    assert!(d.editor.undo());
    assert_ne!(d.editor.doc().current_plane().pixel(30, 12)[3], 0);
    assert_eq!(d.editor.doc().current_plane().pixel(30, 32)[3], 0);
    assert!(d.editor.redo());
    assert_eq!(mousedraw_delta::digest(d.editor.doc()).unwrap(), mousedraw_delta::digest(&op.doc).unwrap());
}

#[test]
fn failed_capture_retries_the_shared_tab_and_blocks_an_older_peer_view() {
    let (mut d, mut s, rx) = session();
    let key = s.key.unwrap();
    let old = s.baseline.as_ref().unwrap().1.clone();
    draw(&mut d, 12, |_| None);
    d.submit_session(&mut s, |_| None);
    assert!(s.uncaptured && s.waiting.is_none());
    assert_eq!((s.epoch, s.seen), (0, 0));
    assert!(Arc::ptr_eq(&s.baseline.as_ref().unwrap().1, &old));
    assert!(rx.try_recv().is_err());
    for cmd in [Cmd::Step(false), Cmd::Sync, Cmd::Retry, Cmd::Fork] {
        assert!(s.action(cmd).is_err());
    }
    let stale = Visible { doc: old.clone(), epoch: 0, serial: 6 };
    d.accept_visible(&mut s, stale, |_| panic!("unposted local ink")).unwrap();
    assert_eq!(d.editor.history().count(), 1);
    d.open_generated(Document::new(27, 12, Depth::Eight).unwrap(), "other".into());
    assert_ne!(key, d.projects.current.key);
    d.submit_session(&mut s, Editor::try_snapshot);
    assert!(!s.uncaptured);
    let queued = edit(&rx);
    assert!(queued.stroke.is_none());
    assert!(Arc::ptr_eq(&queued.before, &old));
    assert_eq!(queued.doc.dimensions(), [128, 96]);
    assert_ne!(queued.doc.current_plane().pixel(30, 12)[3], 0);
    let stale = s.received.take().unwrap();
    d.accept_visible(&mut s, stale, |_| panic!("epoch should reject stale view")).unwrap();
    assert_eq!(d.editor.doc().dimensions(), [27, 12]);
    let shared = d.project_editor(key).unwrap();
    assert_eq!(shared.history().count(), 1);
    assert!(shared.undo() && shared.redo());
    assert_eq!(mousedraw_delta::digest(shared.doc()).unwrap(), mousedraw_delta::digest(&queued.doc).unwrap());
}

#[test]
fn refused_display_copy_retains_history_and_retries_only_the_latest_view() {
    let (mut d, mut s, rx) = session();
    draw(&mut d, 12, Editor::try_snapshot);
    d.submit_session(&mut s, Editor::try_snapshot);
    let op = edit(&rx);
    let mut peer = (*op.doc).clone();
    peer.active_mut().pixels.row_mut(44, 72, 128)[0] = [4195, 44, 39, 0];
    let peer = Arc::new(peer);
    let view = Visible { doc: peer.clone(), epoch: op.epoch, serial: 7 };
    d.accept_visible(&mut s, view, |_| None).unwrap();
    assert!(s.retry_display && s.received.is_some());
    assert_eq!(s.seen, 0);
    assert_eq!(d.editor.history().count(), 1);
    assert_eq!(d.editor.doc().current_plane().pixel(44, 72), [0; 4]);
    assert!(Arc::ptr_eq(&s.baseline.as_ref().unwrap().1, &op.doc));
    let retry = s.received.take().unwrap();
    d.accept_visible(&mut s, retry, Document::try_history_copy).unwrap();
    assert!(!s.retry_display);
    assert_eq!(s.seen, 7);
    assert!(Arc::ptr_eq(&s.baseline.as_ref().unwrap().1, &peer));
    assert_eq!(d.editor.doc().current_plane().pixel(44, 72), [4195, 44, 39, 0]);
    assert_ne!(d.editor.doc().current_plane().pixel(30, 12)[3], 0);
}

#[test]
fn queued_policy_status_cannot_overwrite_a_new_click_or_count_a_failed_command() {
    let (mut d, mut s, rx) = session();
    s.host = false;
    let (send, replies) = mpsc::sync_channel(3);
    s.replies = replies;
    let manual = Policy { mode: Mode::Manual, seconds: 29 };
    let live = Policy { mode: Mode::Live, seconds: 60 };
    let report = |order, policy| Reply::Status(Arc::new(Status {
        guest_policy: Some((order, policy)), ..Default::default()
    }));
    send.try_send(report(0, live)).ok().unwrap();
    s.action(Cmd::Policy(manual)).unwrap();
    d.lan.policy = manual;
    d.lan.minutes = false;
    assert!(s.action(Cmd::Policy(live)).is_err());
    d.receive_lan(&mut s).unwrap();
    assert_eq!(d.lan.policy, manual);
    assert!(!d.lan.minutes);
    assert!(matches!(rx.try_recv(), Ok(Cmd::Policy(p)) if p == manual));
    send.try_send(report(1, manual)).ok().unwrap();
    d.receive_lan(&mut s).unwrap();
    assert_eq!(d.lan.policy, manual);
    send.try_send(report(1, live)).ok().unwrap();
    d.receive_lan(&mut s).unwrap();
    assert_eq!(d.lan.policy, live);
    assert!(d.lan.minutes);
}
