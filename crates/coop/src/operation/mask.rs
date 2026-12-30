//! Synthetic MDC6 replay compatibility, with no sockets or user data.
use super::*;
use mousedraw_canvas::{Brush,Depth,Tiles,Tool};

fn fixture(depth:Depth,blank:u16,x:f32)->(Document,Replay) {
    let mut d=Document::new(256,128,depth).unwrap();
    d.active_mut().mask=Some(Tiles::default());
    d.active_mut().mask_default=blank;
    d.active_mut().pixels.row_mut(198,41,256)[0]=[12336,2056,4626,65535];
    let ink=if blank==0 {65535} else {0};
    let replay=Replay{
        layer:d.active, mask:true,
        spec:StrokeSpec{
            tool:Tool::Brush, color:[ink,ink,ink,65535],seed:63,
            brush:Brush{size:48., ratio:0.25, hardness:1., pressure_size:false,
                follow_initial:true, opacity:0.79, spacing:0.08, ..Default::default()}.normalized()
        },
        points:vec![InkPoint::new(x,35.5,1.,1100),InkPoint::new(x,71.5,1.,6100)],
        up:Some(InkPoint::new(x,86.5,1.,9300)),
    };
    (d,replay)
}

#[test]
fn only_retracted_virtual_nonzero_eight_bit_mask_pages_need_tile_transport() {
    for (depth,blank,x,up,needs_tiles) in [
        (Depth::Eight,65535,116.5,true,true),
        (Depth::Eight,92*257,116.5,false,true),
        (Depth::Sixteen,65535,116.5,true,false),
        (Depth::Sixteen,92*257,116.5,false,false),
        (Depth::Eight,0,116.5,true,false),
        (Depth::Eight,65535,72.5,true,false),
    ] {
        let (d,mut s)=fixture(depth,blank,x);
        if !up {s.up=None;}
        assert!(s.portable());
        let before=delta::digest(&d).unwrap();
        let local=s.apply(&d).unwrap();
        assert!(!local.edit_mask);
        assert_eq!(local.active,d.active);
        assert_eq!(local.active_layer().mask_weight(198,41),blank);
        assert_ne!(local.active_layer().mask_weight(x as u32,56),blank);
        let proposal=Proposal::prepare(7,1,&d,&local,Some(s),DEFAULT_BUDGET).unwrap().unwrap();
        assert_eq!(matches!(proposal.action,Action::Tiles(_)),needs_tiles);
        let data=postcard::to_allocvec(&proposal).unwrap();
        let inbound:Proposal=postcard::from_bytes(&data).unwrap();
        let out=inbound.apply(&d,true,DEFAULT_BUDGET).unwrap();
        assert_eq!(delta::digest(&out).unwrap(),delta::digest(&local).unwrap());
        assert_eq!(delta::digest(&d).unwrap(),before);
    }
}

#[test]
fn real_masks_and_ordinary_ink_keep_their_small_wire_form() {
    for mode in 0..3 {
        let (mut d,mut s)=fixture(Depth::Eight,65535,116.5);
        match mode {
            0=>s.mask=false,
            1=>s.spec.brush.follow_initial=false,
            _=>{
                let right=d.active_mut().mask.as_mut().unwrap();
                right.row_mut_with(198,41,256,[0,0,0,u16::MAX])[0]=[0,0,0,9252];
            }
        }
        let local=s.apply(&d).unwrap();
        let op=Proposal::prepare(7,1,&d,&local,Some(s),DEFAULT_BUDGET).unwrap().unwrap();
        assert!(matches!(op.action,Action::Ink(_)));
        let out=op.apply(&d,true,DEFAULT_BUDGET).unwrap();
        assert_eq!(delta::digest(&out).unwrap(),delta::digest(&local).unwrap());
        if mode==2 {assert_eq!(out.active_layer().mask_weight(198,41),9252);}
    }
}

#[test]
fn incompatible_historical_ink_cannot_rebase_a_black_page_into_newer_pixels() {
    let (d,s)=fixture(Depth::Eight,65535,116.5);
    let local=s.apply(&d).unwrap();
    let mut op=Proposal::prepare(7,1,&d,&local,Some(s.clone()),DEFAULT_BUDGET).unwrap().unwrap();
    assert!(matches!(op.action,Action::Tiles(_)));
    op.action=Action::Ink(Arc::new(s));
    let mut old=local.clone();
    old.active_mut().mask.as_mut().unwrap().row_mut(128,0,256)[0]=[0;4];
    op.target=delta::digest(&old).unwrap();
    let mut current=d.clone();
    current.active_mut().pixels.row_mut(91,17,256)[0]=[514,1028,771,65535];
    let before=delta::digest(&current).unwrap();
    assert_ne!(before,op.base);
    assert_eq!(delta::context(&current).unwrap(),op.context);
    assert!(op.apply(&d,true,DEFAULT_BUDGET).is_err());
    assert!(op.apply(&current,false,DEFAULT_BUDGET).is_err());
    assert_eq!(delta::digest(&current).unwrap(),before);
    assert_eq!(current.active_layer().mask_weight(198,41),65535);
}

fn wire(msg:Message)->Message {
    Message::decode(&msg.encode(DEFAULT_BUDGET).unwrap(),DEFAULT_BUDGET).unwrap()
}

fn flush(h:&mut Authority,r:&mut Replica) {
    for _ in 0..32 {
        let sent=r.drain();
        let any=!sent.is_empty();
        for packet in sent {h.receive(r.device(),wire(packet)).unwrap();}
        let updates=h.drain(r.device());
        if updates.is_empty() && !any {return;}
        for packet in updates {r.receive(wire(packet)).unwrap();}
    }
    panic!("no acknowledgement");
}

#[test]
fn virtual_mask_retraction_commits_once_and_keeps_each_peers_edit_target() {
    use crate::protocol::Body;
    for depth in [Depth::Eight,Depth::Sixteen] {
        let (mut doc,s)=fixture(depth,65535,116.5);
        doc.layers.push(mousedraw_canvas::Layer::empty(2,"B"));
        doc.active=2;
        let mut host=Authority::new(404,1,doc,DEFAULT_BUDGET).unwrap();
        let mut client=Replica::new(7,DEFAULT_BUDGET).unwrap();
        host.receive(7,wire(client.connect())).unwrap();
        flush(&mut host,&mut client);
        assert!(client.ready());
        let mut local=s.apply(client.doc().unwrap()).unwrap();
        local.active=1;
        local.edit_mask=true;
        let expected=delta::digest(&canonical(&local)).unwrap();
        client.mark_local(local,Some(s)).unwrap();
        let offer=wire(client.drain().pop().unwrap());
        assert!(matches!(&offer.body,Body::Offer(_,ops) if ops.len()==1 &&
            matches!(ops[0].action,Action::Tiles(_))==(depth==Depth::Eight)));
        host.receive(7,offer.clone()).unwrap();
        host.receive(7,offer).unwrap();
        flush(&mut host,&mut client);
        assert_eq!((host.revision(),client.revision(),client.pending()),(1,1,0));
        assert!(host.conflict().is_none() && client.conflict().is_none());
        let replica=client.doc().unwrap();
        assert_eq!((host.doc().active,host.doc().edit_mask),(2,false));
        assert_eq!((replica.active,replica.edit_mask),(1,true));
        for view in [host.doc(),replica] {
            assert_eq!(delta::digest(&canonical(view)).unwrap(),expected);
            let l=view.layer(1).unwrap();
            assert_eq!(l.mask_weight(198,41),65535);
            assert_ne!(l.mask_weight(116,56),65535);
        }
    }
}
