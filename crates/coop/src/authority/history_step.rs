use super::*;
use mousedraw_canvas::Depth;
use mousedraw_legacy::transfer::PRIVATE;
use std::sync::atomic::{AtomicBool, Ordering};

fn blank() -> Document {
    Document::new(96, 72, Depth::Sixteen).unwrap()
}

fn paint(mut d: Document, x: u32) -> Document {
    d.active_mut().pixels.row_mut(x, 10, 96)[0] = [3, 941, 19873, 0];
    d
}

fn restricted(mut d: Document) -> Document {
    d.metadata.insert("settings".into(), r#"{"apiKey":""}"#.into());
    d
}

fn settle(h: &mut Authority, r: &mut Replica) {
    for _ in 0..64 {
        let mut exchanged = false;
        for packet in r.drain() {
            h.receive(r.device(), packet).unwrap();
            exchanged = true;
        }
        for packet in h.drain(r.device()) {
            r.receive(packet).unwrap();
            exchanged = true;
        }
        if !exchanged {
            assert!(r.ready());
            assert_eq!(r.pending() + h.pending(), 0);
            assert_eq!(r.revision(), h.revision());
            assert_eq!(delta::digest(h.doc()).unwrap(), delta::digest(r.doc().unwrap()).unwrap());
            return;
        }
    }
    panic!("history operation failed to settle");
}

fn pair(stop: Arc<AtomicBool>) -> (Authority, Replica) {
    let mut h = Authority::with_context(91, 1, blank(), DEFAULT_BUDGET,
        Context::from_stop(stop.clone())).unwrap();
    let mut r = Replica::with_context(2, DEFAULT_BUDGET, Context::from_stop(stop)).unwrap();
    h.receive(2, r.connect()).unwrap();
    settle(&mut h, &mut r);
    (h, r)
}

#[test]
fn stale_or_rejected_host_history_never_creates_or_replaces_a_local_branch() {
    let (mut h, mut r) = pair(Arc::default());
    let stale = h.shared_doc();
    h.mark_local(paint(blank(), 3), None).unwrap();
    settle(&mut h, &mut r);
    let current = h.shared_doc();
    let stats = h.stats();
    // This disjoint pixel could be merged by ordinary mark_shared. A
    // history command must use exactly the view against which it ran.
    assert_eq!(h.try_history_step(&stale, paint(blank(), 43)).unwrap_err(), STALE_STEP);
    let different_origin = Arc::new(h.doc().clone());
    assert_eq!(h.try_history_step(&different_origin, blank()).unwrap_err(), STALE_STEP);
    assert_eq!(h.try_history_step(&current, restricted(blank())).unwrap_err(), PRIVATE);
    assert!(h.conflict().is_none() && h.take_conflict().is_none());
    assert!(h.drain(2).is_empty());
    assert!(Arc::ptr_eq(&current, &h.shared_doc()));
    assert_eq!(h.stats(), stats);
    h.try_history_step(&current, blank()).unwrap();
    settle(&mut h, &mut r);
    assert_eq!(h.revision(), 2);
    assert!(r.doc().unwrap().current_plane().is_empty());

    // A rejected ordinary edit must still retain the actual user's branch.
    let now = h.shared_doc();
    let original = restricted(paint(blank(), 34));
    assert_eq!(h.mark_local(original.clone(), None).unwrap_err(), PRIVATE);
    assert!(h.try_history_step(&now, paint(blank(), 7)).is_err());
    assert_eq!(delta::digest(&h.take_conflict().unwrap()).unwrap(), delta::digest(&original).unwrap());
    assert!(Arc::ptr_eq(&now, &h.shared_doc()));
}

#[test]
fn rejected_replica_history_cannot_be_retried_as_an_already_displayed_edit() {
    let (mut h, mut r) = pair(Arc::default());
    let stale = r.shared_doc().unwrap();
    h.mark_local(paint(blank(), 3), None).unwrap();
    settle(&mut h, &mut r);
    let current = r.shared_doc().unwrap();
    let stats = r.stats();
    assert_eq!(r.try_history_step(&stale, paint(blank(), 43)).unwrap_err(), STALE_STEP);
    let different_origin = Arc::new(r.doc().unwrap().clone());
    assert_eq!(r.try_history_step(&different_origin, blank()).unwrap_err(), STALE_STEP);
    assert_eq!(r.try_history_step(&current, restricted(blank())).unwrap_err(), PRIVATE);
    assert_eq!(r.stats(), stats);
    assert!(r.conflict().is_none() && r.drain().is_empty());
    assert!(Arc::ptr_eq(&current, &r.shared_doc().unwrap()));
    r.retry().unwrap();
    settle(&mut h, &mut r);
    assert_eq!(h.revision(), 1);
    r.try_history_step(&current, blank()).unwrap();
    settle(&mut h, &mut r);
    assert_eq!(h.revision(), 2);
    assert!(h.doc().current_plane().is_empty());

    let original = restricted(paint(blank(), 28));
    assert_eq!(r.mark_local(original.clone(), None).unwrap_err(), PRIVATE);
    let visible = r.shared_doc().unwrap();
    assert!(r.try_history_step(&visible, paint(blank(), 16)).is_err());
    assert_eq!(r.conflict(), Some(PRIVATE));
    assert_eq!(delta::digest(&r.accept_authority().unwrap()).unwrap(), delta::digest(&original).unwrap());
}

#[test]
fn cancelled_steps_leave_the_unacknowledged_edit_and_both_cursors_untouched() {
    let stop = Arc::new(AtomicBool::new(false));
    let (mut h, mut r) = pair(stop.clone());
    r.mark_local(paint(blank(), 39), None).unwrap();
    let local = r.shared_doc().unwrap();
    let host = h.shared_doc();
    let stats = [h.stats(), r.stats()];
    assert_eq!(r.pending(), 1);
    stop.store(true, Ordering::Release);
    assert!(h.try_history_step(&host, paint(blank(), 11)).is_err());
    assert!(r.try_history_step(&local, blank()).is_err());
    assert_eq!([h.stats(), r.stats()], stats);
    assert!(Arc::ptr_eq(&host, &h.shared_doc()));
    assert!(Arc::ptr_eq(&local, &r.shared_doc().unwrap()));
    assert!(h.conflict().is_none() && r.conflict().is_none());
}
