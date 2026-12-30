use super::*;
use mousedraw_filters::icc::{Kind,Profile,Settings,write_cmyk};

const CAP:usize=32<<20;

// Each image contains a coloured transparent pixel, one ink sample near
// black, and a second row. No encoded artwork or printer profile is needed.
fn source(bits:u16,alpha:bool,planar:bool,orientation:u16,associated:bool)->Vec<u8>{
    let samples=if alpha{5}else{4};
    let mut data=vec![];
    let mut pixels=[
        [0u16,65535,0,0,0],
        [0,0,0,65535,32768],
        [137,0,291,0,65535],
        [0,0,65535,0,65535],
        [65535,0,0,0,65535],
        [0,0,0,0,65535]
    ];
    if associated{pixels[1]=[32768,0,0,0,32768];}
    let parts=if planar{samples}else{1};
    for part in 0..parts{
        for px in &pixels{
            for (i,&v) in px.iter().take(samples).enumerate(){
                if planar&&i!=part{continue;}
                if bits==16{data.extend(v.to_le_bytes());}else{data.push((v>>8) as u8);}
            }
        }
    }
    let count=13+usize::from(alpha);
    let depths=8+2+12*count+4;
    let offsets=depths+samples*2;
    let lengths=offsets+parts*4;
    let body=lengths+parts*4;
    let bytes=data.len()/parts;
    let fields=[
        (256u16,4u16,1,3usize),(257,4,1,2),(258,3,samples,depths),(259,3,1,1),(262,3,1,5),
        (273,4,parts,if planar{offsets}else{body}),(274,3,1,orientation as usize),(277,3,1,samples),
        (278,4,1,2),(279,4,parts,if planar{lengths}else{bytes}),(284,3,1,if planar{2}else{1}),
        (332,3,1,1),(334,3,1,4),(338,3,1,if associated{1}else{2}),
    ];
    let mut out=b"II*\0\x08\0\0\0".to_vec();
    out.extend((count as u16).to_le_bytes());
    for &(tag,kind,n,value) in fields.iter().take(count){
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend((n as u32).to_le_bytes());
        out.extend((value as u32).to_le_bytes());
    }
    out.extend([0u8;4]);
    for _ in 0..samples{out.extend(bits.to_le_bytes());}
    for i in 0..parts{out.extend(((body+i*bytes) as u32).to_le_bytes());}
    for _ in 0..parts{out.extend((bytes as u32).to_le_bytes());}
    out.extend(data);
    out
}

#[test]
fn untagged_separations_keep_black_distinct_from_alpha_and_preserve_the_raw_data(){
    let ctx=Context::standalone();
    for (bits,alpha,planar) in [(16,true,false),(16,false,false),(8,true,false),(8,false,true)]{
        let data=source(bits,alpha,planar,1,false);
        let import=from_bytes(&data,CAP,&ctx).unwrap();
        assert!(import.warnings.iter().any(|s|s==ESTIMATE));
        let d=import.doc;
        assert_eq!(d.dimensions(),[3,2]);
        assert_eq!(d.depth,if bits==16{Depth::Sixteen}else{Depth::Eight});
        let p=&d.layers[0].pixels;
        assert_eq!(p.pixel(0,0),[65535,0,65535,if alpha{0}else{65535}]);
        assert_eq!(p.pixel(1,0),[0,0,0,if !alpha{65535}else if bits==8{32896}else{32768}]);
        if bits==16{assert_eq!(p.pixel(2,0),[65535-137,65535,65535-291,65535]);}
        assert_eq!(p.pixel(1,1),[0,65535,65535,65535]);
        assert_eq!(d.assets[ORIGINAL_KEY].as_ref(),data.as_slice());
        assert!(!d.assets.contains_key(ICC_KEY));
    }
}

#[test]
fn orientation_and_associated_ink_do_not_change_the_coverage_plane(){
    let ctx=Context::standalone();
    let input=source(16,true,false,6,true);
    let doc=from_bytes(&input,CAP,&ctx).unwrap().doc;
    assert_eq!(doc.dimensions(),[2,3]);
    let p=&doc.layers[0].pixels;
    assert_eq!(p.pixel(1,1),[0,65535,65535,32768]);
    assert_eq!(p.pixel(0,0),[65535,65535,0,65535]);
    let mut invalid=input;
    // InkSet 2 denotes device-specific spot inks, which cannot be interpreted
    // as process C, M, Y, K simply by counting the samples.
    invalid[10+11*12+8]=2;
    assert!(from_bytes(&invalid,CAP,&ctx).is_err());
}

fn put(dst:&mut [u8],at:usize,v:u32){dst[at..at+4].copy_from_slice(&v.to_be_bytes());}

// Tiny synthetic reciprocal LUTs. The output is deliberately neutral and
// cannot be mistaken for a physical printer calibration.
fn table(from:usize,to:usize)->Vec<u8>{
    let mut bytes=vec![0;52];
    bytes[..4].copy_from_slice(b"mft2");
    bytes[8]=from as u8;bytes[9]=to as u8;bytes[10]=2;
    for i in [12,28,44]{put(&mut bytes,i,65536);}
    bytes[49]=2;bytes[51]=2;
    for _ in 0..from{bytes.extend([0,0,255,255]);}
    for i in 0..(1<<from){
        if from==4{
            for n in [31595u16,32768,27030]{
                bytes.extend((if i&1==0{n}else{0}).to_be_bytes());
            }
        }else{
            bytes.extend([0;6]);
            bytes.extend((if i&2==0{65535u16}else{0}).to_be_bytes());
        }
    }
    for _ in 0..to{bytes.extend([0,0,255,255]);}
    bytes
}
fn ink_profile()->Arc<[u8]>{
    let mut bytes=Profile::builtin(Kind::Srgb).bytes().unwrap()[..128].to_vec();
    bytes[12..24].copy_from_slice(b"prtrCMYKXYZ ");
    bytes[84..100].fill(0);
    bytes.resize(132+5*12,0);
    put(&mut bytes,128,5);
    let mut white=vec![0u8;20];white[..4].copy_from_slice(b"XYZ ");
    for (i,v) in [63190u32,65536,54061].into_iter().enumerate(){put(&mut white,8+4*i,v);}
    for (i,(key,data)) in [(b"wtpt",white),(b"A2B0",table(4,3)),(b"A2B1",table(4,3)),(b"B2A0",table(3,4)),(b"B2A1",table(3,4))].into_iter().enumerate(){
        let offset=bytes.len() as u32;
        let pos=132+i*12;
        bytes[pos..pos+4].copy_from_slice(key);
        put(&mut bytes,pos+4,offset);
        put(&mut bytes,pos+8,data.len() as u32);
        bytes.extend(data);
        bytes.resize(bytes.len().next_multiple_of(4),0);
    }
    let n=bytes.len() as u32;
    put(&mut bytes,0,n);
    bytes.into()
}

#[test]
fn generated_print_profile_roundtrips_through_the_actual_separation_writer(){
    let ctx=Context::standalone();
    let mut doc=Document::new(2,65,Depth::Sixteen).unwrap();
    doc.dpi=240.;
    doc.active_mut().pixels.row_mut(0,0,2)[0]=[0,0,0,50000];
    doc.active_mut().pixels.row_mut(0,64,2)[1]=[65535,65535,65535,29137];
    let profile=ink_profile();
    let settings=Settings{target:Profile::import(profile.clone(),"合成分色").unwrap(),..Default::default()};
    let mut bytes=vec![];
    write_cmyk(&mut bytes,&doc,&settings,true,&ctx).unwrap();
    let result=from_bytes(&bytes,CAP,&ctx).unwrap();
    assert!(result.warnings.iter().any(|s|s==PRINT));
    assert_eq!(result.doc.dpi,240.);
    let pixels=&result.doc.layers[0].pixels;
    let black=pixels.pixel(0,0);
    let white=pixels.pixel(1,64);
    assert!(black[0]<white[0]);
    assert_eq!(black[3],50000);
    assert_eq!(white[3],29137);
    assert_eq!(result.doc.assets["interchange.profile.1"],profile);
    assert!(!result.doc.assets.contains_key(ICC_KEY));
    let data=mousedraw_mds::encode(&result.doc,1,&ctx).unwrap();
    let repacked=mousedraw_mds::decode_with_limit(&data,CAP,&ctx).unwrap();
    assert_eq!(repacked.layers[0].pixels.pixel(1,64),white);
    assert_eq!(repacked.assets[ORIGINAL_KEY].as_ref(),bytes.as_slice());
}
