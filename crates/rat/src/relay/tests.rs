use super::*;
use crate::{Settings,tests::{png,request}};

fn connect()->(Bridge,Bridge){
    // Never call the unconnected client. These tests exercise framing only.
    let local=Client::new(12233).unwrap();
    let mut host=Bridge::host(&local,LIMIT).unwrap();
    let offer=host.take_frame().unwrap();
    assert!(Bridge::is_offer(&offer));
    let guest=Bridge::guest(&offer,LIMIT).unwrap();
    (host,guest)
}

#[test]
fn round_trip_binary_envelope_and_disallow_extra_attachments(){
    let mut j=request("easy-use");
    j.token=crate::client::identifier().unwrap();
    j.mode="inpaint".into();
    j.image=Some(png());
    j.mask=Some(png());
    let mut bytes=codec::Plan::serialize(j,LIMIT).unwrap();
    let (codec::Query::Generate(meta),parts)=codec::unpack(&bytes).unwrap() else{panic!()};
    let recovered=meta.job(parts).unwrap();
    assert_eq!(recovered.image.unwrap(),png());
    assert_eq!(recovered.mask.unwrap(),png());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    let (codec::Query::Generate(meta),parts)=codec::unpack(&bytes).unwrap()else{panic!()};
    assert!(meta.job(parts).is_err());
    let raw=vec![0;12];
    assert!(codec::output(Settings::default(),vec![&raw],"easy-use").is_err());
}

#[test]
fn frame_limit_order_and_single_use_grant(){
    let mut out=Outbox::default();
    let bytes=vec![11;900_000];
    out.queue(4,GENERATE,bytes.clone(),MIB).unwrap();
    let mut inbox=Inbox::default();
    let first=out.take(5).unwrap();
    assert!(first.len()<=256*1024);
    let head=Frame::decode(&first).unwrap();
    assert!(inbox.push(&head,MIB).unwrap().is_none());
    assert!(inbox.push(&head,MIB).is_err());
    assert!(Inbox::default().push(&head,1024).is_err());
    let mut done=false;
    while let Some(data)=out.take(5){
        if let Some(payload)=inbox.push(&Frame::decode(&data).unwrap(),MIB).unwrap(){
            assert_eq!(payload,bytes);
            done=true
        }
    }
    assert!(done);
    let (mut host,mut guest)=connect();
    assert!(Bridge::host(&guest.client().unwrap(),MIB).is_err());
    assert!(host.decide(2,true).is_err());
    let old=host.grant;
    let revoke=host.revoke();
    guest.receive(&revoke).unwrap();
    assert!(guest.is_closed());
    let (mut current,_)=connect();
    current.receive(&frame::control(old,REVOKE,0,&[])).unwrap();
    assert!(!current.is_closed());
}

#[test]
fn interrupted_transfer_cannot_be_replayed_or_answered_by_a_guest(){
    let (mut host,_guest)=connect();
    let mut out=Outbox::default();
    out.queue(1,GENERATE,vec![42;700_000],MIB).unwrap();
    let packet=out.take(host.grant).unwrap();
    host.receive(&packet).unwrap();
    host.receive(&frame::control(host.grant,CANCEL,1,&[])).unwrap();
    assert!(host.receive(&packet).is_err());
    assert!(host.is_closed());
    let (mut host,_)=connect();
    assert!(host.receive(&frame::control(host.grant,RESULT,1,b"not-approved")).is_err());
    assert!(host.is_closed());
}
