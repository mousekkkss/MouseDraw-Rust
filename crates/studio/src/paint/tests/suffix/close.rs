//! The final worker reply is ready but has not reached the editor when
//! the window asks to close. Only the real flush or frame may receive it.
use super::*;
use crate::{Event, Request, desk::Desk, project::Closing};

fn awaiting_retry(mobile: bool, refused: bool) -> (Desk, Editor, Editor) {
    let mut d = Desk::new(Default::default(), mobile, None);
    d.size = [960, 600];
    d.keep_current();
    d.open_generated(Document::new(160, 40, Depth::Sixteen).unwrap(), "合成画稿".into());
    assert!(d.editor.begin(contact(false)));
    d.editor.push(point(5));
    assert!(d.editor.end());
    d.editor.saved_revision(d.editor.revision());
    let previous = Editor::new(d.editor.doc().clone());
    let (tx, work) = sync_channel(2);
    let (reply, rx) = sync_channel(2);
    d.paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    assert!(d.paint.start(&mut d.editor, contact(true), point(0)));
    let down = work.try_recv().unwrap();
    let mut worker = Editor::new(previous.doc().clone());
    let mut rejected = execute(&mut worker, &down);
    rejected.refused = true;
    assert!(reply.try_send(rejected).is_ok());
    d.paint.poll(&mut d.editor, &mut d.timing);
    assert!(d.paint.trails[0].retry);
    assert!(work.try_recv().unwrap().ticket.upgrade().is_none());
    d.paint.release_at(&mut d.editor, InkPoint::new(21., 18., 0., 8000), Instant::now());
    let retry = work.try_recv().unwrap();
    assert!(retry.retry && retry.end);
    let mut final_pixels = Editor::new(previous.doc().clone());
    let mut sealed = execute(&mut final_pixels, &retry);
    assert_eq!(sealed.sealed, Some(true));
    sealed.refused = refused;
    assert!(retry.redirect.as_ref().unwrap().try_send(sealed).is_ok());
    assert!(d.paint.busy() && d.editor.drawing() && !d.paint.refused_contact);
    (d, previous, final_pixels)
}

fn request(d: &mut Desk, all: bool) {
    if all {
        d.event(Event::Close);
    } else {
        d.prompt_close(false);
    }
}

fn kept(d: &Desk, key: u64, previous: &Editor) {
    assert_eq!(d.projects.current.key, key);
    assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
    assert!(d.close && d.projects.closing.is_none() && d.projects.leaving.is_none());
    assert!(!d.paint.busy() && !d.editor.unsaved() && d.editor.can_undo());
    assert_eq!(d.paint.committed, 0);
    same_plane(&d.editor, previous);
}

#[test]
fn close_flush_of_a_refused_retry_requires_acknowledgement_before_tab_or_exit() {
    for all in [false, true] {
        let (mut d, previous, _) = awaiting_retry(!all, true);
        let key = d.projects.current.key;
        request(&mut d, all);
        kept(&d, key, &previous);
        assert_eq!(d.message, Desk::REFUSED_STROKE);
        // A second OS close and a whole UI frame cannot serve as consent.
        d.event(Event::Close);
        let _ = d.run(Duration::from_millis(16));
        kept(&d, key, &previous);
        d.cancel_close();
        d.tick_projects();
        assert!(!d.close && d.projects.current.key == key);
        assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
        request(&mut d, all);
        if all {
            assert!(d.requests.iter().any(|r| matches!(r, Request::Exit)));
        } else {
            assert_ne!(d.projects.current.key, key);
            assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
        }
    }
}

#[test]
fn successful_retry_still_offers_the_normal_save_dialog_and_can_undo_the_new_ink() {
    for all in [false, true] {
        let (mut d, previous, final_pixels) = awaiting_retry(!all, false);
        let key = d.projects.current.key;
        request(&mut d, all);
        let mode = if all { Closing::All } else { Closing::Tab };
        assert!(d.close && d.projects.closing == Some(mode));
        assert!(d.projects.leaving.is_none() && d.projects.current.key == key);
        assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
        assert!(d.editor.unsaved() && !d.paint.refused_contact);
        assert_eq!(d.paint.committed, 1);
        same_plane(&d.editor, &final_pixels);
        d.cancel_close();
        assert!(d.editor.undo() && !d.editor.unsaved());
        same_plane(&d.editor, &previous);
    }
}

#[test]
fn queued_switch_does_not_hide_the_refusal_or_resume_when_the_notice_is_dismissed() {
    let (mut d, previous, _) = awaiting_retry(true, true);
    let key = d.projects.current.key;
    let other = d.projects.tabs[0].file.key;
    d.choose_tab(other);
    assert!(d.projects.awaiting_open() && !d.close);
    let _ = d.run(Duration::from_millis(16));
    kept(&d, key, &previous);
    assert!(!d.projects.awaiting_open());
    d.cancel_close();
    d.tick_projects();
    assert_eq!(d.projects.current.key, key);
    d.choose_tab(other);
    d.tick_projects();
    assert_eq!(d.projects.current.key, other);
    same_plane(d.project_editor(key).unwrap(), &previous);
}

#[test]
fn final_refusal_while_waiting_for_clean_exit_does_not_consume_it_as_a_clean_save() {
    let (mut d, previous, _) = awaiting_retry(false, true);
    let key = d.projects.current.key;
    d.projects.leaving = Some(Closing::All);
    let _ = d.run(Duration::from_millis(16));
    kept(&d, key, &previous);
    d.cancel_close();
    d.tick_projects();
    assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
}

#[test]
fn a_batch_cannot_close_another_tab_before_reporting_the_refused_stroke() {
    let (mut d, previous, _) = awaiting_retry(false, true);
    let key = d.projects.current.key;
    d.finish_ink();
    assert!(d.paint.refused_contact);
    assert!(d.tabs_command(16));
    d.tick_tabs();
    kept(&d, key, &previous);
    d.cancel_close();
    for _ in 0..4 {
        d.tick_projects();
        d.tick_tabs();
    }
    assert_eq!(d.projects.current.key, key);
    assert_eq!(d.projects.tabs.len(), 1);
    assert!(!d.close && !d.projects.awaiting_open());
}

#[test]
fn gallery_flush_warns_before_hiding_the_canvas_and_accepts_a_successful_retry() {
    for refused in [true, false] {
        let (mut d, previous, final_pixels) = awaiting_retry(true, refused);
        let key = d.projects.current.key;
        assert!(!d.gallery.open && !d.paint.refused_contact);
        d.show_gallery();
        if refused {
            kept(&d, key, &previous);
            assert_eq!(d.message, Desk::REFUSED_STROKE);
            assert!(!d.gallery.open);
            d.cancel_close();
            d.tick_projects();
            assert!(!d.gallery.open && d.projects.current.key == key);
            d.show_gallery();
            same_plane(&d.editor, &previous);
        } else {
            assert_eq!(d.paint.committed, 1);
            assert!(d.editor.unsaved() && d.editor.can_undo());
            same_plane(&d.editor, &final_pixels);
        }
        assert!(d.gallery.open && !d.close && !d.paint.busy());
        assert_eq!(d.projects.current.key, key);
        assert!(!d.requests.iter().any(|r| matches!(r, Request::Exit)));
    }
}
