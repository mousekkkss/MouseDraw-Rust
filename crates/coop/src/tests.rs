use super::*;
mod directory_cost;
mod length;
use crate::operation::Action;
use crate::protocol::Body;
use mousedraw_canvas::{Brush, Depth, InkPoint, Layer, Selection, StrokeSpec, Tool};
use mousedraw_ink::Texture;

fn blank() -> Document {
    Document::new(256, 128, Depth::Sixteen).unwrap()
}

#[test]
fn stopping_the_background_session_cancels_new_embedded_updates_on_either_side(){
    use mousedraw_workset::Context;
    use std::sync::atomic::{AtomicBool,Ordering};
    let stop=Arc::new(AtomicBool::new(false));
    let mut h=Authority::with_context(715,1,blank(),DEFAULT_BUDGET,Context::from_stop(stop.clone())).unwrap();
    let mut c=Replica::with_context(9,DEFAULT_BUDGET,Context::from_stop(stop.clone())).unwrap();
    h.receive(9,wire(c.connect())).unwrap();
    settle(&mut h,&mut c);
    let before=fingerprint(h.doc());
    let mut changed=blank();
    let content=mousedraw_mds::encode_embedded(&changed,DEFAULT_BUDGET,&Context::standalone()).unwrap();
    changed.assets.insert("example".into(),content.into());
    stop.store(true,Ordering::Release);
    assert!(h.mark_local(changed.clone(),None).is_err());
    assert_eq!(fingerprint(h.doc()),before);
    assert!(c.mark_local(changed,None).is_err());
    assert!(c.drain().iter().all(|m|!matches!(&m.body,Body::Offer(..))));
    assert!(Authority::with_context(716,1,blank(),DEFAULT_BUDGET,Context::from_stop(stop.clone())).is_err());
    assert!(Replica::with_context(11,DEFAULT_BUDGET,Context::from_stop(stop)).is_err());
}

#[test]
fn credential_metadata_never_reaches_bootstrap_journal_or_a_deferred_offer(){
    let mut bad=blank();
    bad.metadata.insert("settings".into(),r#"{"api\u004bey":"example"}"#.into());
    assert_eq!(Authority::new(8,1,bad.clone(),DEFAULT_BUDGET).err().unwrap(),mousedraw_legacy::transfer::PRIVATE);
    let mut h=host(blank());
    let mut c=attach(&mut h,7);
    let mut changed=h.doc().clone();
    let bytes=mousedraw_mds::encode_embedded(&bad,DEFAULT_BUDGET,&mousedraw_workset::Context::standalone()).unwrap();
    changed.assets.insert("mousedraw.smart.source.test".into(),bytes.into());
    assert_eq!(h.mark_local(changed,None).unwrap_err(),mousedraw_legacy::transfer::PRIVATE);
    assert_eq!(h.revision(),0);
    assert!(h.doc().assets.is_empty());
    assert!(h.take_conflict().unwrap().assets.contains_key("mousedraw.smart.source.test"));
    assert_eq!(c.mark_local(bad,None).unwrap_err(),mousedraw_legacy::transfer::PRIVATE);
    assert!(c.retry().is_err());
    assert!(c.drain().iter().all(|m|!matches!(&m.body,Body::Offer(..))));
    let local=c.accept_authority().unwrap();
    assert!(local.metadata.contains_key("settings"));
    assert!(c.doc().unwrap().metadata.is_empty());
    settle(&mut h,&mut c);
    equal(&h,&c);
}

#[test]
fn ordinary_layer_and_project_metadata_still_sync_with_a_compact_child(){
    let mut d=blank();
    let mut child=blank();
    child.metadata.insert("guides".into(),r#"{"offset":3,"tokenCount":83,"seed":12}"#.into());
    let raw=mousedraw_mds::encode_embedded(&child,DEFAULT_BUDGET,&mousedraw_workset::Context::standalone()).unwrap();
    d.assets.insert("mousedraw.crop.original.v1".into(),raw.into());
    let mut h=host(d);
    let mut c=attach(&mut h,8);
    let mut changed=c.doc().unwrap().clone();
    changed.active_mut().metadata.insert("labels".into(),r#"{"color":"blue"}"#.into());
    c.mark_local(changed,None).unwrap();
    settle(&mut h,&mut c);
    equal(&h,&c);
}

fn host(doc: Document) -> Authority {
    Authority::new(715, 1, doc, DEFAULT_BUDGET).unwrap()
}
fn wire(m: Message) -> Message {
    let frames = m.frames(DEFAULT_BUDGET).unwrap();
    let mut decoder = Decoder::new(DEFAULT_BUDGET);
    let mut result = None;
    for f in frames {
        assert!(result.is_none() && f.len() <= MAX_FRAME);
        result = decoder.push(&f).unwrap();
    }
    result.unwrap()
}
fn settle(h: &mut Authority, c: &mut Replica) {
    for _ in 0..128 {
        let mut progress = false;
        for m in c.drain() {
            progress = true;
            h.receive(c.device(), wire(m)).unwrap();
        }
        for m in h.drain(c.device()) {
            progress = true;
            c.receive(wire(m)).unwrap();
        }
        if !progress {
            return;
        }
    }
    panic!("acknowledgment loop");
}
fn attach(h: &mut Authority, id: Device) -> Replica {
    let mut c = Replica::new(id, DEFAULT_BUDGET).unwrap();
    let hello = c.connect();
    assert!(hello.is_handshake());
    h.receive(id, wire(hello)).unwrap();
    settle(h, &mut c);
    assert!(c.ready());
    assert_eq!(c.revision(), h.revision());
    assert_eq!(h.acknowledged(id), Some(h.revision()));
    c
}
fn fingerprint(d: &Document) -> Digest {
    delta::digest(&canonical(d)).unwrap()
}
fn equal(h: &Authority, c: &Replica) {
    assert!(c.conflict().is_none(), "{:?}", c.conflict());
    assert_eq!(h.revision(), c.revision());
    assert_eq!(c.pending(), 0);
    assert_eq!(fingerprint(h.doc()), fingerprint(c.doc().unwrap()));
}
fn stroke(seed: u64, y: f32) -> Replay {
    Replay {
        layer: 1,
        mask: false,
        spec: StrokeSpec {
            tool: Tool::Brush,
            brush: Brush {
                size: 17.,
                opacity: 0.7,
                pressure_smoothing: 0.58,
                stabilization: 0.43,
                size_jitter: 0.18,
                angle_jitter: 0.5,
                ..Brush::studio_default(Tool::Brush)
            },
            seed,
            color: [seed as u16 * 71 + 201, 1337, 30567, 65535],
        },
        points: vec![
            InkPoint::new(34.25, y, 0.13, 3000),
            InkPoint::new(98.35, y + 4., 0.78, 10000),
        ],
        up: Some(InkPoint::new(141.13, y, 0.17, 15000)),
    }
}
fn ink(c: &mut Replica, s: Replay) {
    let after = s.apply(c.doc().unwrap()).unwrap();
    c.mark_local(after, Some(s)).unwrap();
}
fn stamp(mut d: Document, x: u32, value: u16) -> Document {
    let w = d.width;
    d.active_mut().pixels.row_mut(x, 10, w)[0] = [value, 71, 321, 65535];
    d
}

#[test]
fn mirrored_pen_remains_one_replay_across_the_wire() {
    use mousedraw_ink::Symmetry;
    let mut h = host(blank());
    let mut sender = attach(&mut h, 5);
    let mut peer = attach(&mut h, 6);
    let mut replay = stroke(3, 24.);
    replay.spec.brush.symmetry = Symmetry::XY;
    assert!(replay.portable());
    ink(&mut sender, replay);
    let offer = wire(sender.drain().pop().unwrap());
    assert!(matches!(&offer.body, Body::Offer(_,ops)
        if ops.len()==1 && matches!(ops[0].action,Action::Ink(_))));
    h.receive(5, offer.clone()).unwrap();
    h.receive(5, offer).unwrap();
    settle(&mut h, &mut sender);
    settle(&mut h, &mut peer);
    equal(&h, &sender);
    equal(&h, &peer);
    assert_eq!(h.revision(), 1);
    let layer = h.doc().active_layer();
    for x in [34, 255 - 34] {
        for y in [24, 127 - 24] {
            assert!(layer.pixels.pixel(x, y)[3] > 0);
        }
    }
}

#[test]
fn ink6_falls_back_for_short_pending_classic_pulls_but_replays_fine_ones() {
    use mousedraw_ink::Sampling;
    for (depth, forced, portable) in [
        (Depth::Eight, false, false),
        (Depth::Sixteen, false, true),
        (Depth::Sixteen, true, false),
    ] {
        let mut doc = Document::new(256, 128, depth).unwrap();
        for x in 16..30 {
            doc.active_mut().pixels.row_mut(x, 20, 256)[0] = [(x * 1000) as u16, 2001, 33127, 65535];
        }
        let mut drag = stroke(17, 20.5);
        drag.spec.tool = Tool::Smudge;
        let mut brush = Brush { size:16., spacing:0.25, smudge_strength:1.,
            ..Brush::studio_default(Tool::Smudge) };
        if forced { brush.sampling = Sampling::Classic; }
        drag.spec.brush = brush.normalized().for_precision(depth == Depth::Sixteen);
        drag.points = vec![
            InkPoint::new(20.5,20.5,1.,1001),
            InkPoint::new(21.5,20.5,1.,3001),
            InkPoint::new(22.5,20.5,0.5,5001),
        ];
        drag.up = Some(InkPoint::new(22.5,20.5,0.,7001));
        assert_eq!(drag.portable(), portable);
        assert_eq!(postcard::to_allocvec(&drag).is_ok(), portable);
        let mut clear = drag.clone();
        clear.up = Some(InkPoint::new(28.5,20.5,1.,7001));
        // At a 0.5 px maximum pitch, every 2 px subdivision has a mask.
        clear.spec.brush.spacing = 0.03125;
        assert!(clear.portable());
        let reference = drag.apply(&doc).unwrap();
        let mut h = host(doc);
        let mut sender = attach(&mut h, 5);
        let mut other = attach(&mut h, 6);
        ink(&mut sender,drag);
        let offer = wire(sender.drain().pop().unwrap());
        assert!(matches!(&offer.body, Body::Offer(_,ops)
            if ops.len() == 1 && matches!(ops[0].action, Action::Ink(_)) == portable));
        h.receive(5,offer).unwrap();
        settle(&mut h,&mut sender);
        settle(&mut h,&mut other);
        equal(&h,&sender);
        equal(&h,&other);
        assert_eq!(fingerprint(h.doc()),fingerprint(&reference));
    }
}

#[test]
fn independent_pressure_lanes_and_grouped_smudges_replay_across_mdc5() {
    use mousedraw_ink::{Driver, InputSource};
    let mut h = host(blank());
    let mut sender = attach(&mut h, 5);
    let mut peer = attach(&mut h, 6);
    let mut draw = stroke(1, 45.);
    let driver = |source| Driver { source, minimum: 0.23, ..Driver::default() };
    let controls = &mut draw.spec.brush.controls;
    controls.size = vec![driver(InputSource::Pressure), driver(InputSource::Speed)];
    controls.flow = vec![Driver::default(), driver(InputSource::Fade)];
    controls.opacity = vec![driver(InputSource::Progress)];
    let mut drag = stroke(2, 45.);
    drag.spec.tool = Tool::Smudge;
    drag.spec.brush = Brush::studio_default(Tool::Smudge);
    drag.spec.brush.set_smudge_flow(0.5);
    assert!(!drag.portable());
    assert!(postcard::to_allocvec(&drag).is_err());
    drag.spec.brush.set_smudge_flow(1.);
    assert!(drag.portable());
    for op in [draw, drag] {
        assert!(op.portable());
        let before = fingerprint(h.doc());
        ink(&mut sender, op);
        let message = sender.drain().pop().unwrap();
        assert!(matches!(&message.body, Body::Offer(_,ops)
            if ops.len() == 1 && matches!(ops[0].action,Action::Ink(_))));
        let mut legacy = message.frames(DEFAULT_BUDGET).unwrap().remove(0);
        assert_eq!(&legacy[..4], b"MDC6");
        for old in [b"MDC4",b"MDC5"] {
            legacy[..4].copy_from_slice(old);
            let reason=Decoder::new(DEFAULT_BUDGET).push(&legacy).err().unwrap();
            assert!(reason.contains("版本不兼容"));
        }
        h.receive(5, wire(message)).unwrap();
        settle(&mut h, &mut sender);
        settle(&mut h, &mut peer);
        equal(&h, &sender);
        equal(&h, &peer);
        assert_ne!(fingerprint(h.doc()), before);
    }
    assert_eq!(h.revision(), 2);
}

#[test]
fn grouped_scatter_smudge_travels_as_exact_tiles_instead_of_different_legacy_marks() {
    let mut h = host(blank());
    let mut sender = attach(&mut h, 5);
    let mut peer = attach(&mut h, 6);
    ink(&mut sender, stroke(3, 39.));
    settle(&mut h, &mut sender);
    settle(&mut h, &mut peer);
    let mut replay = stroke(5, 39.);
    replay.spec.tool = Tool::Smudge;
    replay.spec.brush = Brush {
        size: 28., scatter: 0.18, count: 3, pressure_size: false,
        ..Brush::studio_default(Tool::Smudge)
    }.normalized();
    assert!(replay.spec.brush.requires_smudge_tiles());
    assert!(!replay.portable());
    assert!(postcard::to_allocvec(&replay).is_err());
    let before = fingerprint(h.doc());
    ink(&mut sender, replay);
    let offer = wire(sender.drain().pop().unwrap());
    assert!(matches!(&offer.body, Body::Offer(_, ops)
        if ops.len() == 1 && matches!(ops[0].action, Action::Tiles(_))));
    h.receive(5, offer).unwrap();
    settle(&mut h, &mut sender);
    settle(&mut h, &mut peer);
    assert_ne!(fingerprint(h.doc()), before);
    equal(&h, &sender);
    equal(&h, &peer);
}

#[test]
fn mirrored_sectors_keep_mdc6_compatible_by_sending_exact_tiles(){
    use mousedraw_ink::Symmetry;
    let mut h=host(blank());
    let mut sender=attach(&mut h,5);
    let mut peer=attach(&mut h,6);
    let mut replay=stroke(3,24.);
    replay.spec.brush.symmetry=Symmetry::fan(3,0.75,true,false);
    assert!(!replay.portable());
    assert!(postcard::to_allocvec(&replay).is_err());
    ink(&mut sender,replay);
    let offer=wire(sender.drain().pop().unwrap());
    assert!(matches!(&offer.body,Body::Offer(_,ops)
        if ops.len()==1 && matches!(ops[0].action,Action::Tiles(_))));
    h.receive(5,offer).unwrap();
    settle(&mut h,&mut sender);
    settle(&mut h,&mut peer);
    equal(&h,&sender);
    equal(&h,&peer);
    assert_eq!(h.revision(),1);
}

#[test]
fn invalid_or_over_budget_symmetry_is_never_a_remote_replay() {
    use mousedraw_ink::Symmetry;
    let mut replay = stroke(5, 16.);
    replay.spec.brush.symmetry = Symmetry::Radial(255);
    assert!(!replay.portable());
    replay.spec.brush = Brush {
        size: 4096.,
        ..Brush::default()
    };
    assert!(replay.portable());
    replay.spec.brush.symmetry = Symmetry::Radial(24);
    assert!(!replay.portable());
}

#[test]
fn concurrent_same_layer_replay_is_ordered_once_and_keeps_viewports_private() {
    let mut original = blank();
    original.layers.push(Layer::empty(2, "第二层"));
    let mut h = host(original.clone());
    let mut a = attach(&mut h, 2);
    let mut b = attach(&mut h, 3);
    let mut focus = a.doc().unwrap().clone();
    focus.active = 2;
    a.mark_local(focus, None).unwrap();
    assert_eq!(a.pending(), 0);
    let one = stroke(12, 36.);
    let two = stroke(27, 35.);
    let three = stroke(33, 33.);
    ink(&mut a, one.clone());
    ink(&mut b, two.clone());
    let a_offer = a.drain().pop().unwrap();
    let b_offer = b.drain().pop().unwrap();
    assert!(matches!(&a_offer.body,Body::Offer(_,ops) if matches!(ops[0].action,Action::Ink(_))));
    let local = three.apply(&original).unwrap();
    h.mark_local(local.clone(), Some(three)).unwrap();
    h.receive(3, wire(b_offer.clone())).unwrap();
    h.receive(3, wire(b_offer)).unwrap();
    assert_eq!(h.revision(), 2);
    for msg in h.drain(2) {
        a.receive(wire(msg)).unwrap();
    }
    assert_eq!(a.pending(), 1);
    let expected = one.apply(&two.apply(&local).unwrap()).unwrap();
    assert_eq!(fingerprint(a.doc().unwrap()), fingerprint(&expected));
    let visible = a.generation();
    h.receive(2, wire(a_offer)).unwrap();
    settle(&mut h, &mut a);
    settle(&mut h, &mut b);
    equal(&h, &a);
    equal(&h, &b);
    assert_eq!(a.generation(), visible);
    assert_eq!(a.doc().unwrap().active, 2);
    assert_eq!(h.doc().active, 1);
    assert_eq!(h.revision(), 3);
    assert_eq!(h.stats().duplicates, 1);
    assert_eq!(fingerprint(h.doc()), fingerprint(&expected));
}

#[test]
fn mask_target_is_explicit_even_when_host_edits_another_layer() {
    let mut d = blank();
    let mut extra = Layer::empty(7, "蒙版");
    extra.mask = Some(Default::default());
    extra.mask_default = 0;
    d.layers.push(extra);
    let mut h = host(d);
    let mut c = attach(&mut h, 2);
    let mut s = stroke(41, 24.);
    s.layer = 7;
    s.mask = true;
    s.spec.color = [65535; 4];
    let mut local = s.apply(c.doc().unwrap()).unwrap();
    local.active = 7;
    local.edit_mask = true;
    c.mark_local(local, Some(s)).unwrap();
    settle(&mut h, &mut c);
    equal(&h, &c);
    assert_eq!(Focus::of(h.doc()).0, 1);
    assert!(!h.doc().edit_mask);
    assert!(c.doc().unwrap().edit_mask);
    let layer = h.doc().layer(7).unwrap();
    assert_eq!(layer.pixels.len(), 0);
    assert!(layer.mask.as_ref().unwrap().pixel(98, 28)[3] > 0);
}

#[test]
fn reordered_offers_wait_for_the_missing_id_and_reconnect_survives_lost_ack() {
    let mut h = host(blank());
    let mut c = attach(&mut h, 4);
    ink(&mut c, stroke(10, 26.));
    ink(&mut c, stroke(18, 56.));
    let mut gap = c.drain().pop().unwrap();
    if let Body::Offer(_, batch) = &mut gap.body {
        assert_eq!(batch.len(), 2);
        batch.remove(0);
    } else {
        panic!("expected one coalesced batch");
    }
    h.receive(4, wire(gap)).unwrap();
    assert_eq!(h.revision(), 0);
    h.receive(4, wire(c.resend())).unwrap();
    assert_eq!(h.revision(), 2);
    let delayed = h.drain(4).pop().unwrap();
    h.disconnect(4);
    ink(&mut c, stroke(8, 87.));
    let reconnect = c.connect();
    h.receive(4, wire(reconnect)).unwrap();
    settle(&mut h, &mut c);
    assert_eq!(h.revision(), 3);
    let prev = c.generation();
    c.receive(wire(delayed)).unwrap();
    assert_eq!(prev, c.generation());
    equal(&h, &c);
}

#[test]
fn conflicting_pixels_remain_local_and_discarded_ids_cannot_arrive_late() {
    let mut h = host(blank());
    let mut c = attach(&mut h, 2);
    let local = stamp(c.doc().unwrap().clone(), 18, 131);
    c.mark_local(local.clone(), None).unwrap();
    let late = c.drain().pop().unwrap();
    h.mark_local(stamp(h.doc().clone(), 18, 132), None).unwrap();
    h.receive(2, wire(late.clone())).unwrap();
    settle(&mut h, &mut c);
    assert!(c.conflict().is_some() && c.retry().is_err());
    assert_eq!(fingerprint(c.doc().unwrap()), fingerprint(&local));
    assert_eq!(
        fingerprint(&c.accept_authority().unwrap()),
        fingerprint(&local)
    );
    settle(&mut h, &mut c);
    h.receive(2, wire(late)).unwrap();
    settle(&mut h, &mut c);
    assert_eq!(h.doc().current_plane().pixel(18, 10)[0], 132);
    assert_eq!(h.revision(), 1);
    equal(&h, &c);
    ink(&mut c, stroke(4, 42.));
    settle(&mut h, &mut c);
    equal(&h, &c);
    assert_eq!(h.revision(), 2);
}

#[test]
fn ordinary_patches_merge_disjoint_pixels_in_one_rgba16_page() {
    let mut h = host(stamp(blank(), 10, 120));
    let mut c = attach(&mut h, 3);
    c.mark_local(stamp(c.doc().unwrap().clone(), 11, 121), None)
        .unwrap();
    h.mark_local(stamp(h.doc().clone(), 12, 122), None).unwrap();
    settle(&mut h, &mut c);
    equal(&h, &c);
    for x in 10..=12 {
        assert_eq!(h.doc().current_plane().pixel(x, 10)[0], 110 + x as u16);
    }
}

#[test]
fn newly_selected_pixels_and_changed_metadata_guard_pending_strokes() {
    for kind in 0..2 {
        let mut h = host(blank());
        let mut c = attach(&mut h, 6);
        ink(&mut c, stroke(4, 52.));
        let pending = fingerprint(c.doc().unwrap());
        let mut doc = h.doc().clone();
        if kind == 0 {
            doc.selection = Some(Selection::rectangle(doc.dimensions(), [7, 7], [64, 88]));
        } else {
            doc.metadata
                .insert("test:config".into(), Arc::from("updated"));
        }
        h.mark_local(doc, None).unwrap();
        settle(&mut h, &mut c);
        assert_eq!(h.revision(), 1);
        assert!(c.conflict().is_some());
        assert_eq!(pending, fingerprint(c.doc().unwrap()));
        assert_eq!(h.doc().active_layer().pixels.len(), 0);
    }
}

#[test]
fn stale_ui_snapshots_replay_concurrent_ink_and_preserve_failed_host_edits() {
    let mut h = host(blank());
    let ui = h.doc().clone();
    let a = stroke(3, 41.);
    let b = stroke(5, 43.);
    let first = a.apply(&ui).unwrap();
    let expected = b.apply(&first).unwrap();
    h.mark_local(first, Some(a)).unwrap();
    h.mark_from(&ui, b.apply(&ui).unwrap(), Some(b)).unwrap();
    assert_eq!(fingerprint(h.doc()), fingerprint(&expected));
    let old = h.doc().clone();
    let local = stamp(old.clone(), 12, 13);
    h.mark_local(stamp(old.clone(), 12, 14), None).unwrap();
    assert!(h.mark_from(&old, local.clone(), None).is_err());
    assert_eq!(h.revision(), 3);
    assert_eq!(h.doc().current_plane().pixel(12, 10)[0], 14);
    assert_eq!(
        fingerprint(&h.take_conflict().unwrap()),
        fingerprint(&local)
    );
    assert!(h.conflict().is_none());
}

#[test]
fn picture_resources_and_inexact_replays_only_send_result_tiles() {
    let mut h = host(blank());
    let mut c = attach(&mut h, 7);
    let mut s = stroke(2, 69.);
    s.spec.brush.tip = Texture::new(2, 2, vec![7, 100, 59999, 65535]);
    assert!(!s.portable());
    let mut engine = mousedraw_canvas::Editor::new(c.doc().unwrap().clone());
    engine.begin(s.spec.clone());
    for p in &s.points {
        engine.push(*p);
    }
    engine.end_at(s.up.unwrap());
    let original = engine.doc().clone();
    c.mark_local(original.clone(), Some(s)).unwrap();
    c.mark_local(stamp(original, 13, 4321), Some(stroke(6, 13.)))
        .unwrap();
    let batch = c.drain().pop().unwrap();
    assert!(
        matches!(&batch.body,Body::Offer(_,ops) if ops.len()==2 && ops.iter().all(|op|matches!(op.action,Action::Tiles(_))))
    );
    h.receive(7, wire(batch)).unwrap();
    settle(&mut h, &mut c);
    equal(&h, &c);
    assert_eq!(h.doc().current_plane().pixel(13, 10)[0], 4321);
}

#[test]
fn shared_exact_endpoints_survive_confirmation_focus_changes_and_local_conflicts() {
    let mut initial = blank();
    initial.layers.push(mousedraw_canvas::Layer::empty(2, "focus"));
    let initial = Arc::new(initial);
    assert!(matches!(canonical_view(&initial).unwrap(), std::borrow::Cow::Borrowed(_)));
    let mut h = Authority::with_shared_context(
        814, 1, initial.clone(), DEFAULT_BUDGET, mousedraw_workset::Context::standalone(),
    ).unwrap();
    assert!(Arc::ptr_eq(&initial, &h.shared_doc()));
    let mine = Arc::new(stamp((*initial).clone(), 13, 99));
    h.mark_shared(&initial, mine.clone(), None).unwrap();
    assert!(Arc::ptr_eq(&mine, &h.shared_doc()));
    let mut c = attach(&mut h, 8);
    let before = c.shared_doc().unwrap();
    assert!(std::ptr::eq(&*before, c.confirmed().unwrap()));
    let next = Arc::new(stamp((*before).clone(), 14, 123));
    c.mark_shared(&before, next.clone(), None).unwrap();
    assert!(Arc::ptr_eq(&next, &c.shared_doc().unwrap()));
    settle(&mut h, &mut c);
    equal(&h, &c);
    assert!(Arc::ptr_eq(&next, &c.shared_doc().unwrap()));
    let mut focus = (*next).clone();
    focus.active = 2;
    let focus = Arc::new(focus);
    c.mark_shared(&next, focus.clone(), None).unwrap();
    assert_eq!(c.doc().unwrap().active, 2);
    assert_eq!(next.active, 1);
    assert_eq!(c.pending(), 0);
    assert_eq!(canonical_view(&focus).unwrap().active, 1);
    let conflicting = Arc::new(stamp((*mine).clone(), 14, 32767));
    assert!(h.mark_shared(&mine, conflicting.clone(), None).is_err());
    assert_eq!(h.doc().current_plane().pixel(14, 10)[0], 123);
    let mut copy = h.try_take_conflict().unwrap().unwrap();
    assert_eq!(fingerprint(&copy), fingerprint(&conflicting));
    copy.active_mut().pixels.row_mut(14, 10, 15)[0] = [0; 4];
    assert_eq!(conflicting.current_plane().pixel(14, 10)[0], 32767);
}

#[test]
fn queue_backpressure_retains_a_diffable_suffix_and_control_only_does_not_start_upload() {
    let mut h = host(blank());
    let mut c = attach(&mut h, 8);
    for n in 0..MAX_PENDING + 3 {
        let mut next = c.doc().unwrap().clone();
        next.metadata
            .insert("test:note".into(), Arc::from(n.to_string()));
        let next = Arc::new(next);
        let before = c.shared_doc().unwrap();
        let r = c.mark_shared(&before, next.clone(), None);
        assert!(Arc::ptr_eq(&next, &c.shared_doc().unwrap()));
        if n < MAX_PENDING {
            r.unwrap();
        } else {
            assert!(r.is_err());
        }
    }
    assert_eq!(c.pending(), MAX_PENDING + 1);
    assert!(c.drain_control().is_empty());
    assert!(c.stats().queued_bytes < DEFAULT_BUDGET);
    let latest = fingerprint(c.doc().unwrap());
    settle(&mut h, &mut c);
    assert_eq!(h.revision(), (MAX_PENDING + 1) as u64);
    assert_eq!(latest, fingerprint(h.doc()));
    equal(&h, &c);
}

#[test]
fn journal_eviction_triggers_summary_repair_and_a_delayed_snapshot_cannot_rewind() {
    let mut h = host(blank());
    let mut c = Replica::new(9, DEFAULT_BUDGET).unwrap();
    h.receive(9, wire(c.connect())).unwrap();
    assert!(h.drain_control(9).is_empty());
    let old = h.drain(9).pop().unwrap();
    assert!(old.is_snapshot());
    c.receive(wire(old.clone())).unwrap();
    settle(&mut h, &mut c);
    for n in 0..MAX_PENDING + 1 {
        let mut next = h.doc().clone();
        next.metadata
            .insert("test:revision".into(), Arc::from(n.to_string()));
        h.mark_local(next, None).unwrap();
    }
    let control = h.drain(9).pop().unwrap();
    assert!(matches!(control.body, Body::NeedSummary(_)));
    c.receive(wire(control)).unwrap();
    settle(&mut h, &mut c);
    equal(&h, &c);
    assert_eq!(h.stats().repairs, 1);
    assert_eq!(c.stats().repairs, 1);
    let observed = c.generation();
    c.receive(wire(old)).unwrap();
    assert_eq!(observed, c.generation());
    equal(&h, &c);
}

#[test]
fn disconnected_device_watermark_is_preserved_on_cold_reentry() {
    let mut h = host(blank());
    let mut c = attach(&mut h, 7);
    ink(&mut c, stroke(12, 22.));
    settle(&mut h, &mut c);
    let old = c.doc().unwrap().clone();
    h.disconnect(7);
    let mut fresh = attach(&mut h, 7);
    let second = stroke(22, 24.);
    let expected = second.apply(&old).unwrap();
    ink(&mut fresh, second);
    settle(&mut h, &mut fresh);
    equal(&h, &fresh);
    assert_eq!(fingerprint(h.doc()), fingerprint(&expected));
    assert_eq!(h.revision(), 2);
}

#[test]
fn device_binding_budget_and_frame_boundaries_are_checked_before_install() {
    let mut h = host(blank());
    let mut c = Replica::new(12, DEFAULT_BUDGET).unwrap();
    let hello = c.connect();
    assert!(h.receive(13, hello.clone()).is_err());
    let mut data = hello.encode(DEFAULT_BUDGET).unwrap();
    data.push(91);
    assert!(Message::decode(&data, DEFAULT_BUDGET).is_err());
    h.receive(12, hello).unwrap();
    let msg = h.drain(12).pop().unwrap();
    let mut corrupted = msg.frames(DEFAULT_BUDGET).unwrap().pop().unwrap();
    *corrupted.last_mut().unwrap() ^= 1;
    assert!(Decoder::new(DEFAULT_BUDGET).push(&corrupted).is_err());
    assert!(msg.encode(512).is_err());
    let oversized = Message {
        body: Body::Snapshot(
            Checkpoint {
                revision: 0,
                hash: fingerprint(h.doc()),
            },
            0,
            vec![137; MAX_FRAME + 202].into(),
        ),
        ..msg
    };
    let frames = oversized.frames(DEFAULT_BUDGET).unwrap();
    assert_eq!(frames.len(), 2);
    assert!(
        frames
            .iter()
            .all(|f| f.capacity() > f.len() && f.len() <= MAX_FRAME)
    );
    let mut d = Decoder::new(DEFAULT_BUDGET);
    assert!(d.push(&frames[1]).is_err());
    assert!(d.push(&frames[0]).unwrap().is_none());
    assert!(d.push(&frames[1]).unwrap().unwrap().is_snapshot());
    assert!(Decoder::new(1 << 20).push(&frames[0]).is_err());
    assert!(c.receive(oversized).is_err());
    assert!(!c.ready());
}

#[test]
fn legacy_geometry_follows_document_precision_and_rejects_old_ink_layouts() {
    use mousedraw_ink::Sampling;
    let mut replay = stroke(3, 22.);
    replay.spec.brush = Brush {
        size: 23.,
        hardness: 0.65,
        ratio: 0.78,
        pressure_size: false,
        tilt: true,
        sampling: Sampling::Legacy,
        ..Brush::default()
    };
    replay.points[1].tilt_y = 65_f32.to_radians();
    for old in [*b"INK4",*b"INK5"] {
        let raw = postcard::to_allocvec(&(old, &replay.spec)).unwrap();
        let incompatible = postcard::to_allocvec(&(replay.layer, replay.mask, raw, &replay.points, replay.up)).unwrap();
        assert!(postcard::from_bytes::<Replay>(&incompatible).is_err());
    }
    for (depth, mode) in [(Depth::Eight, Sampling::Classic), (Depth::Sixteen, Sampling::Native)] {
        let original = Document::new(256, 128, depth).unwrap();
        let mut forced = replay.clone();
        forced.spec.brush.sampling = mode;
        let reference = fingerprint(&forced.apply(&original).unwrap());
        forced.spec.brush.sampling = if mode == Sampling::Native { Sampling::Classic } else { Sampling::Native };
        assert_ne!(reference, fingerprint(&forced.apply(&original).unwrap()));
        let mut h = host(original);
        let mut sender = attach(&mut h, 5);
        let mut receiver = attach(&mut h, 7);
        ink(&mut sender, replay.clone());
        let message = sender.drain().pop().unwrap();
        assert!(matches!(&message.body, Body::Offer(_, batch)
            if batch.len() == 1 && matches!(batch[0].action, Action::Ink(_))));
        h.receive(5, wire(message)).unwrap();
        settle(&mut h, &mut sender);
        settle(&mut h, &mut receiver);
        equal(&h, &sender);
        equal(&h, &receiver);
        assert_eq!(fingerprint(h.doc()), reference);
    }
}

#[test]
fn a_painter_preset_is_resolved_before_ink6_proof_and_transmission() {
    use mousedraw_ink::{Contact,Sampling};
    let mut replay=stroke(1,21.);
    replay.spec.brush=Brush{size:18.,hardness:0.61,flow:0.25,opacity:0.79,
        sampling:Sampling::LegacyPainter,contact:Contact::Legacy,..Brush::default()};
    assert!(!replay.portable());
    assert!(postcard::to_allocvec(&replay).is_err());
    let inner=postcard::to_allocvec(&(*b"INK6",&replay.spec)).unwrap();
    let raw=postcard::to_allocvec(&(replay.layer,replay.mask,inner,&replay.points,replay.up)).unwrap();
    assert!(postcard::from_bytes::<Replay>(&raw).is_err());
    for (depth,sampling,contact) in [(Depth::Eight,Sampling::Classic,Contact::Standard),
                                    (Depth::Sixteen,Sampling::Native,Contact::Fine)] {
        let original=Document::new(256,128,depth).unwrap();
        let expected=fingerprint(&replay.apply(&original).unwrap());
        let mut h=host(original);
        let mut a=attach(&mut h,5);
        let mut b=attach(&mut h,7);
        ink(&mut a,replay.clone());
        let message=wire(a.drain().pop().unwrap());
        let Body::Offer(_,batch)=&message.body else {panic!("missing offer");};
        let Action::Ink(op)=&batch[0].action else {panic!("expected a portable stroke");};
        assert_eq!((op.spec.brush.sampling,op.spec.brush.contact),(sampling,contact));
        assert!(op.portable());
        h.receive(5,message).unwrap();
        settle(&mut h,&mut a);
        settle(&mut h,&mut b);
        equal(&h,&a);
        equal(&h,&b);
        assert_eq!(fingerprint(h.doc()),expected);
    }
}

#[test]
fn linked_heads_keep_ten_fields_and_separate_heads_sync_only_final_pixels() {
    use mousedraw_ink::{DualMode, DualStroke, DualTip, TipShape};
    let tip = DualTip {
        mode: DualMode::Hard, shape: TipShape::Diamond, scale: 1.3, ratio: 0.82,
        angle: 0.43, strength: 0.75, hardness: 0.39, offset_x: 0.1, offset_y: -0.17,
        ..DualTip::default()
    };
    // Include the next field in both directions to catch stream misalignment.
    let old = (tip.mode, tip.shape, &tip.tip, tip.scale, tip.ratio, tip.angle,
        tip.strength, tip.hardness, tip.offset_x, tip.offset_y);
    let frozen = postcard::to_allocvec(&(old, 0xC5D2_u16)).unwrap();
    assert_eq!(postcard::to_allocvec(&(&tip, 0xC5D2_u16)).unwrap(), frozen);
    let decoded: (DualTip, u16) = postcard::from_bytes(&frozen).unwrap();
    assert_eq!(decoded, (tip.clone(), 0xC5D2));
    let mut base = stroke(19, 34.);
    base.spec.brush.dual = Some(tip.clone());
    let raw = postcard::to_allocvec(&base).unwrap();
    let after: Replay = postcard::from_bytes(&raw).unwrap();
    assert_eq!(after.spec.brush, base.spec.brush);
    for (depth, strength) in [(Depth::Eight, 0.75), (Depth::Sixteen, 0.75), (Depth::Sixteen, 0.)] {
        let mut replay = base.clone();
        let head = DualTip { independent: Some(DualStroke { spacing:0.74, count:3,
            ..Default::default() }), strength, ..tip.clone() };
        assert!(postcard::to_allocvec(&head).is_err());
        replay.spec.brush.dual = Some(head);
        assert!(!replay.portable());
        assert!(postcard::to_allocvec(&replay).is_err());
        let initial = Document::new(256,128,depth).unwrap();
        let expected = fingerprint(&replay.apply(&initial).unwrap());
        assert_ne!(expected, fingerprint(&initial));
        let mut h = host(initial);
        let mut author = attach(&mut h, 5);
        let mut peer = attach(&mut h, 7);
        ink(&mut author, replay);
        let offer = wire(author.drain().pop().unwrap());
        assert!(matches!(&offer.body, Body::Offer(_,ops)
            if ops.len()==1 && matches!(ops[0].action,Action::Tiles(_))));
        h.receive(5, offer).unwrap();
        settle(&mut h, &mut author);
        settle(&mut h, &mut peer);
        equal(&h, &author);
        equal(&h, &peer);
        assert_eq!(fingerprint(h.doc()), expected);
    }
}

#[test]
fn restricted_tip_slots_and_nonfinite_nested_controls_never_enter_a_replay() {
    use mousedraw_ink::{Driver, DualTip, InputSource, TipSequence};
    for slot in 0..12 {
        let mut s = stroke(1, 12.);
        let texture = Texture::new(2, 1, vec![11, 65431]).unwrap();
        let b = &mut s.spec.brush;
        match slot {
            0 => b.tip = Some(texture),
            1 => b.texture = Some(texture),
            2 => {
                b.dual = Some(DualTip {
                    tip: Some(texture),
                    ..DualTip::default()
                })
            }
            3 => {
                b.sequence = Some(TipSequence {
                    tips: vec![texture],
                    ..TipSequence::default()
                })
            }
            4 => b.opacity = f32::NAN,
            5 => {
                b.dual = Some(DualTip {
                    offset_x: f32::INFINITY,
                    ..DualTip::default()
                })
            }
            6 => b.controls.spacing.push(Driver {
                source: InputSource::Speed,
                jitter: f32::NAN,
                ..Driver::default()
            }),
            7 => b.dynamics.size.0 = vec![[0., 0.], [1., f32::NAN]],
            8 => b.controls.size.push(Driver {
                source: InputSource::Tilt, minimum: f32::NAN, ..Driver::default()
            }),
            9 => b.controls.opacity = vec![Driver {
                source: InputSource::Speed, ..Driver::default()
            }; 4],
            10 => b.controls.flow.push(Driver {
                source: InputSource::Pressure, jitter: f32::INFINITY, ..Driver::default()
            }),
            _ => b.fixed_pressure = Some(f32::NEG_INFINITY),
        }
        assert!(!s.portable());
        assert!(postcard::to_allocvec(&s).is_err());
        // Send an envelope constructed without invoking Replay::serialize.
        let inner = postcard::to_allocvec(&(*b"INK6", &s.spec)).unwrap();
        let raw = postcard::to_allocvec(&(s.layer, s.mask, inner, s.points, s.up)).unwrap();
        assert!(postcard::from_bytes::<Replay>(&raw).is_err());
    }
}

#[test]
fn flat_contacts_and_fractional_millisecond_velocity_round_trip_through_both_peers() {
    use mousedraw_ink::{Contact,Curve};
    for depth in [Depth::Eight,Depth::Sixteen] {
        let source=Document::new(256,128,depth).unwrap();
        let mut draw=stroke(9,46.);
        let mut b=Brush {size:72., flow:0.041, flat_deposit:true, contact:Contact::Legacy,
            opacity:0.79, hardness:0.45, pressure_size:false,spacing:0.03,..Brush::default()};
        b.dynamics.velocity_flow=Curve(vec![[0.,0.91],[1.,0.26]]);
        draw.spec.brush=b;
        draw.points=(0..68).map(|i|InkPoint::new(54.+3.*(i%26) as f32,48.5,0.68,1+i*732)).collect();
        draw.up=Some(InkPoint::new(79.5,48.5,0.27,51_313));
        let expected=fingerprint(&draw.apply(&source).unwrap());
        let mut build=draw.clone();
        build.spec.brush.flat_deposit=false;
        assert_ne!(expected,fingerprint(&build.apply(&source).unwrap()));
        let mut h=host(source);
        let mut author=attach(&mut h,7);
        let mut peer=attach(&mut h,8);
        ink(&mut author,draw);
        let message=author.drain().pop().unwrap();
        assert!(matches!(&message.body,Body::Offer(_,batch)
            if batch.len()==1 && matches!(batch[0].action,Action::Ink(_))));
        h.receive(7,wire(message)).unwrap();
        settle(&mut h,&mut author);
        settle(&mut h,&mut peer);
        equal(&h,&author);
        equal(&h,&peer);
        assert_eq!(fingerprint(h.doc()),expected);
    }
}

#[test]
fn excessive_batch_sizes_invalid_contacts_and_oversized_envelopes_are_rejected() {
    let mut h = host(blank());
    let mut c = attach(&mut h, 5);
    ink(&mut c, stroke(7, 42.));
    let mut msg = c.drain().pop().unwrap();
    let Body::Offer(_, batch) = &mut msg.body else {
        panic!("expected a stroke");
    };
    let valid = batch[0].clone();
    batch.resize(MAX_BATCH + 1, valid.clone());
    let raw = postcard::to_allocvec(&msg).unwrap();
    assert!(Message::decode(&raw, DEFAULT_BUDGET).is_err());
    let mut op = (*valid).clone();
    let Action::Ink(stroke) = &mut op.action else {
        panic!("expected a replay");
    };
    Arc::make_mut(stroke).up.as_mut().unwrap().pressure = f32::NAN;
    let Body::Offer(_, batch) = &mut msg.body else {
        unreachable!()
    };
    *batch = vec![Arc::new(op)];
    let raw = postcard::to_allocvec(&msg).unwrap();
    assert!(Message::decode(&raw, DEFAULT_BUDGET).is_err());
    assert!(h.receive(5, msg).is_err());
    assert_eq!(h.revision(), 0);
    let raw = postcard::to_allocvec(&(
        1u64,
        false,
        vec![0u8; 65537],
        vec![InkPoint::default()],
        None::<InkPoint>,
    ))
    .unwrap();
    assert!(postcard::from_bytes::<Replay>(&raw).is_err());
}


#[test]
fn calibrated_thresholds_travel_as_exact_tiles_once_and_survive_mds() {
    use mousedraw_ink::Curve;
    use mousedraw_workset::Context;
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut h = host(Document::new(256,128,depth).unwrap());
        let mut sender = attach(&mut h, 5);
        let mut peer = attach(&mut h, 6);
        for (i, pressure) in [0.5, 0.5001, 0.51].into_iter().enumerate() {
            let y = 20 + i as u32 * 40;
            let mut replay = stroke(3, y as f32);
            let mut brush = Brush { size:32., hardness:1., minimum_size:0., ..Brush::default() };
            if i < 2 {
                brush.dynamics.size = Curve(vec![[0.,0.25],[0.5,0.25],[0.5,0.75],[1.,0.75]]);
            } else {
                brush.pressure_low = 0.50;
                brush.pressure_high = 0.51;
            }
            replay.spec.brush = brush.normalized();
            replay.points = vec![InkPoint::new(32.5,y as f32 + 0.5,pressure,3000)];
            replay.up = None;
            assert!(!replay.portable());
            assert!(postcard::to_allocvec(&replay).is_err());
            ink(&mut sender, replay);
            let expected = fingerprint(sender.doc().unwrap());
            let offer = wire(sender.drain().pop().unwrap());
            assert!(matches!(&offer.body, Body::Offer(_,ops)
                if ops.len()==1 && matches!(ops[0].action,Action::Tiles(_))));
            h.receive(5, offer.clone()).unwrap();
            h.receive(5, offer).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(h.revision(),i as u64+1);
            let plane=&h.doc().active_layer().pixels;
            assert_eq!(plane.pixel(32,y)[3],65535);
            assert_eq!(plane.pixel(40,y)[3] != 0,i >= 1);
            assert_eq!(plane.pixel(46,y)[3] != 0,i == 2);
            let ctx = Context::standalone();
            let bytes = mousedraw_mds::encode(h.doc(),h.revision(),&ctx).unwrap();
            let reopened = mousedraw_mds::decode_with_limit(&bytes,DEFAULT_BUDGET,&ctx).unwrap();
            assert_eq!(expected,fingerprint(&reopened));
        }
        assert_eq!(h.stats().duplicates,3);
    }
}

#[test]
fn tap_profile_tiles_keep_moving_flicks_and_returning_strokes_on_ink6() {
    use mousedraw_ink::Curve;
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut h=host(Document::new(256,128,depth).unwrap());
        let mut sender=attach(&mut h,5);
        let mut peer=attach(&mut h,6);
        for n in 0..5u64 {
            let mut s=stroke(n+1,20.+n as f32*18.);
            let mut b=Brush {size:16.,flow:0.5,hardness:1.,spacing:0.4,pressure_size:false,
                ..Default::default()};
            if n!=0 { b.dynamics.stroke_flow=Curve(vec![[0.,0.25],[1.,1.]]); }
            s.spec.brush=b.normalized();
            let down=InkPoint::new(32.5,20.5+n as f32*18.,1.,3000);
            s.points=vec![down];
            let mut up=InkPoint { time_us:17000,..down };
            match n {
                2=>up.x+=1./2048.,
                3=>up.x+=1./32.,
                4=>s.points.push(InkPoint {x:63.5,time_us:11000,..down}),
                _=>{}
            }
            s.up=Some(up);
            let tiles=matches!(n,1|2);
            assert_eq!(s.portable(),!tiles);
            let inner=postcard::to_allocvec(&(*b"INK6",&s.spec)).unwrap();
            let old=postcard::to_allocvec(&(s.layer,s.mask,inner,&s.points,s.up)).unwrap();
            if tiles {
                assert!(postcard::to_allocvec(&s).is_err());
                assert!(postcard::from_bytes::<Replay>(&old).is_err());
            }else{
                assert_eq!(postcard::to_allocvec(&s).unwrap(),old);
                assert!(postcard::from_bytes::<Replay>(&old).unwrap().portable());
            }
            ink(&mut sender,s);
            let expected=fingerprint(sender.doc().unwrap());
            let packet=wire(sender.drain().pop().unwrap());
            assert!(matches!(&packet.body,Body::Offer(_,ops) if ops.len()==1 &&
                matches!(ops[0].action,Action::Tiles(_))==tiles));
            h.receive(5,packet.clone()).unwrap();
            h.receive(5,packet).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(h.revision(),n+1);
            assert_eq!(fingerprint(h.doc()),expected);
        }
    }
}

#[test]
fn active_pigment_falls_back_to_exact_tiles_while_toolbar_strokes_stay_portable() {
    use mousedraw_ink::{blend::Blend,PaintMode,Pigment};
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut h = host(Document::new(256,128,depth).unwrap());
        let mut sender = attach(&mut h,5);
        let mut peer = attach(&mut h,6);
        for i in 0..4u64 {
            let mut spec = stroke(123+i,36.+2.*i as f32);
            let mut b = spec.spec.brush;
            if i != 0 {
                b.controls.pigment = Some(Pigment {
                    mode: Blend::Multiply, strength: if i==3 {0.} else {0.375}, suggestion:None
                });
            }
            if i==2 { b.paint_mode = PaintMode::Color(Blend::Screen); }
            spec.spec.brush = b.for_precision(depth==Depth::Sixteen);
            assert_eq!(spec.portable(),i != 1);
            assert_eq!(postcard::to_allocvec(&spec).is_ok(),i != 1);
            ink(&mut sender,spec);
            let expected=fingerprint(sender.doc().unwrap());
            let packet=wire(sender.drain().pop().unwrap());
            assert!(matches!(&packet.body,Body::Offer(_,ops) if ops.len()==1 &&
                if i==1 {matches!(ops[0].action,Action::Tiles(_))}
                else {matches!(ops[0].action,Action::Ink(_))}));
            h.receive(5,packet.clone()).unwrap();
            h.receive(5,packet).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(h.revision(),i+1);
            assert_eq!(fingerprint(h.doc()),expected);
        }
    }
}

#[test]
fn independent_contact_wash_sends_exact_tiles_and_restores_legacy_ink_when_off() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut h = host(Document::new(256,128,depth).unwrap());
        let mut sender = attach(&mut h,5);
        let mut peer = attach(&mut h,6);
        for i in 0..3u64 {
            let mut spec = stroke(123 + i,36.+2.*i as f32);
            let b = &mut spec.spec.brush;
            b.sampling = mousedraw_ink::Sampling::Native;
            b.wetness = if i == 0 { 0. } else { 0.73 };
            b.count = 3;
            b.scatter = 0.32;
            b.hue_jitter = 0.8;
            b.controls.contact_wash = i == 1;
            assert_eq!(spec.portable(),i != 1);
            assert_eq!(postcard::to_allocvec(&spec).is_ok(),i != 1);
            ink(&mut sender,spec);
            let expected = fingerprint(sender.doc().unwrap());
            let packet = wire(sender.drain().pop().unwrap());
            assert!(matches!(&packet.body, Body::Offer(_,ops) if ops.len()==1 &&
                if i==1 { matches!(ops[0].action,Action::Tiles(_)) }
                else { matches!(ops[0].action,Action::Ink(_)) }));
            h.receive(5,packet.clone()).unwrap();
            h.receive(5,packet).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(h.revision(),i+1);
            assert_eq!(fingerprint(h.doc()),expected);
        }
    }
}

#[test]
fn layered_colour_randomness_falls_back_only_for_changed_contacts() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut h = host(Document::new(256,128,depth).unwrap());
        let mut sender = attach(&mut h,5);
        let mut peer = attach(&mut h,6);
        for i in 0..4 {
            let mut spec = stroke(6,16.+(i as f32)*30.);
            let b = &mut spec.spec.brush;
            b.classic_random = false;
            b.saturation_jitter = 0.11;
            b.value_jitter = 0.17;
            b.controls.pigment_jitter = if i == 0 { [0.45,0.12] } else { [0.;2] };
            if i == 1 || i == 2 {
                b.controls.background.push(mousedraw_ink::Driver { jitter:0.7, ..Default::default() });
            }
            if i == 2 { b.background_mix = 0.3; }
            let portable = i >= 2;
            assert_eq!(spec.portable(),portable);
            assert_eq!(postcard::to_allocvec(&spec).is_ok(),portable);
            ink(&mut sender,spec);
            let expected = fingerprint(sender.doc().unwrap());
            let packet = wire(sender.drain().pop().unwrap());
            assert!(matches!(&packet.body, Body::Offer(_,ops) if ops.len()==1 &&
                if portable { matches!(ops[0].action,Action::Ink(_)) }
                else { matches!(ops[0].action,Action::Tiles(_)) }));
            h.receive(5,packet.clone()).unwrap();
            h.receive(5,packet).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(h.revision(),i as u64+1);
            assert_eq!(fingerprint(h.doc()),expected);
        }
    }
}

#[test]
fn local_tip_mirror_uses_tiles_and_disabling_it_restores_ink6() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut h = host(Document::new(256,128,depth).unwrap());
        let mut sender = attach(&mut h,5);
        let mut peer = attach(&mut h,6);
        for (i, axes) in [[true,false],[false,true],[true,true],[false,false]].into_iter().enumerate() {
            let mut spec = stroke(6,16.+(i as f32)*30.);
            spec.spec.brush.controls.mirror_jitter = axes;
            let portable = i == 3;
            assert_eq!(spec.portable(), portable);
            assert_eq!(postcard::to_allocvec(&spec).is_ok(), portable);
            ink(&mut sender,spec);
            let expected = fingerprint(sender.doc().unwrap());
            let packet = wire(sender.drain().pop().unwrap());
            assert!(matches!(&packet.body, Body::Offer(_,ops) if ops.len()==1 &&
                if portable { matches!(ops[0].action,Action::Ink(_)) }
                else { matches!(ops[0].action,Action::Tiles(_)) }));
            h.receive(5,packet.clone()).unwrap();
            h.receive(5,packet).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(h.revision(),i as u64+1);
            assert_eq!(fingerprint(h.doc()),expected);
        }
    }
}

#[test]
fn automatic_jitter_sends_only_the_frozen_ink6_choice_after_depth_resolution() {
    let mut raw = stroke(421, 54.);
    raw.spec.brush = Brush {
        size: 12., hardness: 0.7, flow: 0.49, scatter: 0.29, angle_jitter: 0.42,
        size_jitter: 0.39, hue_jitter: 0.25, stabilization: 0.,
        ..Brush::studio_default(Tool::Brush)
    };
    raw.spec.brush.controls.match_sampler_random = true;
    assert!(!raw.portable());
    assert!(postcard::to_allocvec(&raw).is_err());
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut resolved = raw.clone();
        resolved.spec.brush = raw.spec.brush.clone().for_precision(depth == Depth::Sixteen);
        assert!(resolved.portable());
        let bytes = postcard::to_allocvec(&resolved).unwrap();
        let copy: Replay = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(copy.spec.brush.classic_random,depth==Depth::Eight);
        assert!(!copy.spec.brush.controls.match_sampler_random);
        let doc = Document::new(256,128,depth).unwrap();
        assert_eq!(fingerprint(&raw.apply(&doc).unwrap()),fingerprint(&copy.apply(&doc).unwrap()));
        let mut h = host(doc);
        let mut sender = attach(&mut h,5);
        let mut peer = attach(&mut h,6);
        ink(&mut sender,resolved);
        let message = wire(sender.drain().pop().unwrap());
        assert!(matches!(&message.body, Body::Offer(_,ops)
            if ops.len()==1 && matches!(ops[0].action,Action::Ink(_))));
        h.receive(5,message).unwrap();
        settle(&mut h,&mut sender);
        settle(&mut h,&mut peer);
        equal(&h,&sender);
        equal(&h,&peer);
    }
}

#[test]
fn smudge_freezes_a_neutral_mask_before_ink6_and_falls_back_for_scatter() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        for scatter in [false,true] {
            let mut doc=Document::new(256,128,depth).unwrap();
            for y in 12..32 {
                for x in 8..40 {
                    doc.active_mut().pixels.row_mut(x,y,256)[0]=[(x*1303) as u16,177,13015,65535];
                }
            }
            let mut raw=stroke(111,20.5);
            raw.spec.tool=Tool::Smudge;
            raw.spec.brush=Brush {
                size:16., hardness:0.65, pressure_size:false, spacing:0.03125,
                wetness:0.7, hue_jitter:0.4, scatter:if scatter {0.2} else {0.},
                ..Brush::studio_default(Tool::Smudge)
            }.normalized();
            raw.spec.brush.controls.neutral_smudge=true;
            raw.points=vec![InkPoint::new(19.5,20.5,1.,1000),InkPoint::new(22.5,20.5,1.,3000)];
            raw.up=Some(InkPoint::new(24.5,20.5,1.,5000));
            assert!(!raw.portable());
            assert!(postcard::to_allocvec(&raw).is_err());
            assert!(postcard::to_allocvec(&raw.spec.brush.controls).is_err());
            let mut dry=raw.clone();
            dry.spec.brush.controls.neutral_smudge=false;
            dry.spec.brush.hue_jitter=0.;
            dry.spec.brush.wetness=0.;
            dry.spec.brush=dry.spec.brush.for_precision(depth==Depth::Sixteen);
            let expected=fingerprint(&dry.apply(&doc).unwrap());
            assert_ne!(expected,fingerprint(&doc));
            assert_eq!(expected,fingerprint(&raw.apply(&doc).unwrap()));
            let mut h=host(doc);
            let mut sender=attach(&mut h,5);
            let mut peer=attach(&mut h,6);
            ink(&mut sender,raw);
            let message=wire(sender.drain().pop().unwrap());
            let Body::Offer(_,ops)=&message.body else { panic!("expected a stroke") };
            assert_eq!(ops.len(),1);
            match &ops[0].action {
                Action::Ink(replay) => {
                    assert!(!scatter);
                    assert_eq!(postcard::to_allocvec(&**replay).unwrap(),postcard::to_allocvec(&dry).unwrap());
                }
                Action::Tiles(_) => assert!(scatter),
            }
            h.receive(5,message).unwrap();
            settle(&mut h,&mut sender);
            settle(&mut h,&mut peer);
            equal(&h,&sender);
            equal(&h,&peer);
            assert_eq!(fingerprint(h.doc()),expected);
        }
    }
}

#[test]
fn eleven_ink6_controls_stay_positional_and_head_curves_travel_as_authoritative_tiles() {
    use mousedraw_ink::{Controls, Curve, InputSource};
    let mut draw = stroke(6, 24.);
    let c = &mut draw.spec.brush.controls;
    c.force_direction = true;
    c.angle = InputSource::Off;
    c.angle_range = 1.43;
    let fields = (&c.count, &c.scatter, &c.background, &c.spacing, &c.roundness,
        c.angle, c.angle_range, c.force_direction, &c.size, &c.flow, &c.opacity);
    let frozen = postcard::to_allocvec(&(fields, 0x9AD5u16)).unwrap();
    assert_eq!(postcard::to_allocvec(&(&*c, 0x9AD5u16)).unwrap(), frozen);
    let restored: (Controls, u16) = postcard::from_bytes(&frozen).unwrap();
    assert_eq!(restored, (c.clone(), 0x9AD5));
    for axes in [[true,false],[false,true],[true,true]] {
        c.mirror_jitter = axes;
        assert!(postcard::to_allocvec(c).is_err());
    }
    c.mirror_jitter = [false; 2];
    c.pigment_jitter = [0.,0.13];
    assert!(postcard::to_allocvec(c).is_err());
    c.pigment_jitter = [0.; 2];
    c.contact_wash = true;
    assert!(postcard::to_allocvec(c).is_err());
    c.contact_wash = false;
    c.match_sampler_random = true;
    assert!(postcard::to_allocvec(c).is_err());
    c.match_sampler_random = false;
    c.neutral_smudge = true;
    assert!(postcard::to_allocvec(c).is_err());
    c.neutral_smudge = false;
    c.pigment = Some(mousedraw_ink::Pigment {
        mode:mousedraw_ink::blend::Blend::Multiply, ..Default::default()
    });
    assert!(postcard::to_allocvec(c).is_err());
    c.pigment = None;
    assert_eq!(postcard::to_allocvec(&(&*c, 0x9AD5u16)).unwrap(), frozen);
    c.paper_motion = Some(mousedraw_ink::PaperMotion { phase:0.6,..Default::default() });
    assert!(postcard::to_allocvec(c).is_err());
    c.paper_motion = None;
    c.paper_surface = Some(mousedraw_ink::PaperSurface { invert:true,..Default::default() });
    assert!(postcard::to_allocvec(c).is_err());
    c.paper_surface = None;
    c.deposition = Some(mousedraw_ink::Deposition { adhesion: 0.6, glaze: 0.7 });
    assert!(postcard::to_allocvec(c).is_err());
    c.deposition = None;
    c.paper_gradation = Some(0.6);
    assert!(postcard::to_allocvec(c).is_err());
    c.paper_gradation = None;
    c.wet_edges = Some(mousedraw_ink::WetEdges { strength: 0.83, width: 0.095 });
    assert!(postcard::to_allocvec(c).is_err());
    c.wet_edges = None;
    c.paper_recipe = Some(mousedraw_ink::PaperRecipe { source: Some(mousedraw_ink::PaperKind::Graphite), ..Default::default() });
    assert!(postcard::to_allocvec(c).is_err());
    c.paper_recipe = None;
    c.closed_fill = true;
    assert!(postcard::to_allocvec(c).is_err());
    c.closed_fill = false;
    c.ribbon = Some(Default::default());
    assert!(postcard::to_allocvec(c).is_err());
    c.ribbon = None;
    c.head_profile = Curve(vec![[0.,0.], [0.5,0.22], [1.,0.74]]);
    assert!(postcard::to_allocvec(c).is_err());
    assert!(!draw.portable());
    assert!(postcard::to_allocvec(&draw).is_err());
    for depth in [Depth::Eight, Depth::Sixteen] {
        let initial = Document::new(256,128,depth).unwrap();
        let expected = fingerprint(&draw.apply(&initial).unwrap());
        assert_ne!(expected, fingerprint(&initial));
        let mut h = host(initial);
        let mut author = attach(&mut h,5);
        let mut peer = attach(&mut h,7);
        ink(&mut author,draw.clone());
        let packet = wire(author.drain().pop().unwrap());
        assert!(matches!(&packet.body, Body::Offer(_,ops)
            if ops.len()==1 && matches!(ops[0].action,Action::Tiles(_))));
        h.receive(5,packet).unwrap();
        settle(&mut h,&mut author);
        settle(&mut h,&mut peer);
        equal(&h,&author);
        equal(&h,&peer);
        assert_eq!(fingerprint(h.doc()),expected);
    }
}
