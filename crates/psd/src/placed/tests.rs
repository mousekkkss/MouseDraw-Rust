use super::*;
use std::io::Cursor;

const CAP:usize=32<<20;
const ID:&str="7516d94fec7f48a6a1e8940dc537fef3";
const KEY:&str="mousedraw.smart.source.7516d94fec7f48a6a1e8940dc537fef3";
const ORIGIN:[f64;9]=[1.,0.,0.,0.,1.,0.,0.,0.,1.];
const PROJECTION:[f64;9]=[1.2,-0.2,3.75,0.3,1.,-1.,0.04,0.,1.];

fn original()->Document{
    let mut child=Document::new(7,5,Depth::Sixteen).unwrap();
    child.paper=None;
    child.active_mut().name="原稿".into();
    child.active_mut().pixels.row_mut(3,2,7)[0]=[172,3477,1113,ONE];
    child.layers.push(Layer::empty(7,"透明底稿"));
    child
}
fn pair()->Document{
    let ctx=Context::standalone();
    let mut d=Document::new(16,16,Depth::Sixteen).unwrap();
    d.paper=None;
    let bytes=mousedraw_mds::encode_embedded(&original(),8<<20,&ctx).unwrap();
    let digest=sha(&bytes,&ctx).unwrap();
    d.assets.insert(KEY.into(),bytes.into());
    d.layers.push(Layer::empty(2,"副本"));
    for (layer,matrix) in d.layers.iter_mut().zip([ORIGIN,PROJECTION]){
        layer.pixels.row_mut(1,3,16)[0]=[51000,1122,303,45000];
        layer.metadata.insert(effect::SMART.into(),json!({
            "name":"ignored/folder/原稿","format":"mds","digest":digest,"levels":1,
            "id":ID,"matrix":matrix,"reset":ORIGIN,"linked":true,"dimensions":[7,5],
            "variant":17
        }).to_string().into());
    }
    d
}
fn encode(d:&Document,format:Format)->(Vec<u8>,Vec<String>){
    let mut out=Cursor::new(Vec::new());
    let warnings=write(&mut out,d,format,CAP,&Context::standalone()).unwrap();
    (out.into_inner(),warnings)
}
fn open(raw:&[u8])->Imported{
    read(Cursor::new(raw),Mode::Layers,CAP,&Context::standalone()).unwrap()
}
#[test]
fn shared_original_converts_once_to_layered_psb_and_keeps_independent_transforms(){
    for format in [Format::Psd,Format::Psb]{
        let (file,warnings)=encode(&pair(),format);
        assert!(warnings.is_empty(),"{warnings:?}");
        assert_eq!(file.windows(4).filter(|x|*x==b"liFD").count(),1);
        assert_eq!(file.windows(8).filter(|x|*x==b"8BIMSoLd").count(),2);
        assert!(!file.windows(8).any(|x|x==mousedraw_mds::MAGIC));
        let loaded=open(&file);
        assert!(loaded.warnings.is_empty(),"{:?}",loaded.warnings);
        let d=loaded.doc;
        assert_eq!(d.assets.len(),1);
        let raw=&d.assets[KEY];
        assert!(raw.starts_with(b"8BPS\0\x02"));
        let child=open(raw).doc;
        assert_eq!(child.layers.len(),2);
        assert_eq!(child.active_layer().pixels.pixel(3,2),[172,3477,1113,ONE]);
        for (l,expected) in d.layers.iter().zip([ORIGIN,PROJECTION]){
            let v:Value=serde_json::from_str(&l.metadata[effect::SMART]).unwrap();
            assert_eq!(v["id"],ID);
            assert_eq!(v["format"],"psb");
            assert_eq!(v["linked"],false);
            assert_eq!(v["reset"],json!(ORIGIN));
            assert_eq!(v["variant"],17);
            assert_eq!(v["name"],"原稿");
            let m:geometry::Matrix=serde_json::from_value(v["matrix"].clone()).unwrap();
            for (a,b) in m.into_iter().zip(expected){assert!((a-b).abs()<1e-10);}
        }
        let repeated=open(&encode(&d,format).0).doc;
        assert_eq!(repeated.assets[KEY],d.assets[KEY]);
    }
}
#[test]
fn external_or_invalid_payloads_keep_pixels_without_following_links(){
    let (original,_)=encode(&pair(),Format::Psd);
    for (tag,replacement) in [(b"liFD",b"liFE"),(b"liFD",b"liFA"),(b"soLD",b"Bad!") ]{
        let mut damaged=original.clone();
        let at=damaged.windows(4).position(|x|x==tag).unwrap();
        damaged[at..at+4].copy_from_slice(replacement);
        let loaded=open(&damaged);
        assert!(loaded.warnings.iter().any(|s|s==FALLBACK));
        assert!(loaded.doc.assets.contains_key(ORIGINAL_KEY));
        assert!(!loaded.doc.assets.contains_key(KEY));
        for l in &loaded.doc.layers{
            assert!(!effect::smart(l));
            assert_eq!(l.pixels.pixel(1,3),[51000,1122,303,45000]);
        }
    }
}
#[test]
fn corrupt_digest_never_injects_modified_data(){
    let mut d=pair();
    d.assets.insert(KEY.into(),Arc::from(&b"8BPS\0\x02bad"[..]));
    let (file,warnings)=encode(&d,Format::Psb);
    assert!(warnings.iter().any(|s|s==LEGACY));
    assert!(!file.windows(4).any(|x|x==b"liFD"));
    let restored=open(&file);
    assert_eq!(restored.doc.layers[0].pixels.pixel(1,3),[51000,1122,303,45000]);
}
#[test]
fn unsupported_transform_keeps_its_peers_together_and_leaves_other_sources_editable(){
    let mut document=pair();
    let id="0b15e5c46f1a43d281cde2551d6fbfc2";
    document.assets.insert(format!("{PREFIX}{id}"),document.assets[KEY].clone());
    let mut separate=document.active_layer().clone();
    separate.id=3;
    let meta=separate.metadata[effect::SMART].replace(ID,id);
    separate.metadata.insert(effect::SMART.into(),meta.into());
    document.layers.push(separate);
    let mut bytes=encode(&document,Format::Psd).0;
    let at=bytes.windows(8).position(|p|p==b"warpNone").unwrap();
    bytes[at..at+8].copy_from_slice(b"warpFlag");
    for _ in 0..2{
        let imported=open(&bytes);
        assert!(imported.warnings.iter().any(|s|s==FALLBACK));
        assert!(!effect::smart(&imported.doc.layers[0]));
        assert!(!effect::smart(&imported.doc.layers[1]));
        assert!(effect::smart(&imported.doc.layers[2]));
        bytes=encode(&imported.doc,Format::Psb).0;
        assert_eq!(bytes.windows(4).filter(|s|*s==b"liFD").count(),2);
    }
}
#[test]
fn projective_pole_and_quilt_are_never_guessed(){
    let mut m=ORIGIN;m[6]=-0.25;
    assert!(geometry::corners([7,5],m).is_none());
    let flat=Field::List(vec![Field::Real(2.);8]);
    assert!(geometry::placement([7,5],&flat).is_none());
    let f=Fields::from([("quiltWarp".into(),Field::Bool(true))]);
    assert!(!geometry::plain_warp(&f,[7,5]));
}
