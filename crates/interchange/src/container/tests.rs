//! All containers are generated from tiny synthetic samples. No image files
//! or existing profile files are used.
use super::*;

const CAP:usize=32<<20;
const NEXT:usize=8+2+11*12;

fn tiff(little:bool)->Vec<u8>{
    let u16bytes=|v:u16|if little{v.to_le_bytes()}else{v.to_be_bytes()};
    let u32bytes=|v:u32|if little{v.to_le_bytes()}else{v.to_be_bytes()};
    let mut out=if little{b"II*\0".to_vec()}else{b"MM\0*".to_vec()};
    out.extend(u32bytes(8));
    for page in 0..2{
        let bits=out.len()as u32+2+11*12+4;
        let pixels=bits+8;
        let (width,height,depth,bytes)=if page==0{(2,1,8,8)}else{(1,2,16,16)};
        out.extend(u16bytes(11));
        for (id,kind,count,value) in [
            (256,4,1,width),(257,4,1,height),(258,3,4,bits),(259,3,1,1),
            (262,3,1,2),(273,4,1,pixels),(277,3,1,4),(278,4,1,height),
            (279,4,1,bytes),(284,3,1,1),(338,3,1,2)
        ]{
            out.extend(u16bytes(id));out.extend(u16bytes(kind));out.extend(u32bytes(count));
            if kind==3&&count==1 {out.extend(u16bytes(value as u16));out.extend([0;2]);}
            else{out.extend(u32bytes(value));}
        }
        out.extend(u32bytes(if page==0{pixels+bytes}else{0}));
        for _ in 0..4{out.extend(u16bytes(depth));}
        if page==0{out.extend([8,1,75,255,9,3,33,0]);}
        else{for v in [65534,2,17,0,99,1089,1107,35754]{out.extend(u16bytes(v));}}
    }
    out
}

#[test]
fn classic_tiff_keeps_every_page_independent_and_only_the_first_visible(){
    let ctx=Context::standalone();
    for little in [true,false]{
        let source=tiff(little);
        let import=from_bytes(&source,CAP,&ctx).unwrap();
        let doc=import.doc;
        assert!(import.warnings.iter().any(|s|s.contains("2 页")));
        assert!(import.warnings.iter().any(|s|s.contains("左上角")));
        assert_eq!(doc.assets[ORIGINAL_KEY].as_ref(),&source);
        assert_eq!(doc.depth,Depth::Sixteen);
        assert_eq!(doc.dimensions(),[2,2]);
        assert_eq!(doc.layers.len(),3);
        assert_eq!(doc.active,3);
        assert!(doc.layers[0].visible&&!doc.layers[1].visible);
        assert_eq!(doc.layers[0].pixels.pixel(1,0),[9*257,3*257,33*257,0]);
        assert_eq!(doc.layers[1].pixels.pixel(0,0),[65534,2,17,0]);
        assert_eq!(doc.layers[1].pixels.pixel(0,1),[99,1089,1107,35754]);
        assert_eq!(flatten(&doc,false,CAP,&ctx).unwrap().pixel(0,0),[8*257,257,75*257,65535]);
        let data=mousedraw_mds::encode(&doc,4,&ctx).unwrap();
        let resumed=mousedraw_mds::decode_with_limit(&data,CAP,&ctx).unwrap();
        assert_eq!(resumed.assets,doc.assets);
        assert_eq!(resumed.layers[1].metadata,doc.layers[1].metadata);
        assert_eq!(resumed.layers[1].pixels.pixel(0,1),[99,1089,1107,35754]);
        let mut input=Cursor::new(&source);
        let head=signature(&mut input).unwrap();
        let merged=decode(&mut input,head,Mode::Merged,CAP,&ctx).unwrap();
        assert_eq!(merged.doc.layers.len(),2);
        assert_eq!(merged.doc.dimensions(),[2,1]);
        assert!(merged.warnings.iter().any(|s|s.contains("仅导入第一页")));
        assert_eq!(merged.doc.assets[ORIGINAL_KEY].as_ref(),&source);
    }
}

#[test]
fn short_seekable_reads_keep_independent_page_offsets_and_original_bytes(){
    // Split the four-byte IFD links across underlying reads. Neither the
    // decoder's buffered view nor the raw attachment may assume full reads.
    struct Short<'a>(Cursor<&'a [u8]>);
    impl Read for Short<'_>{
        fn read(&mut self, dst:&mut [u8])->io::Result<usize>{
            let n=dst.len().min(3);
            self.0.read(&mut dst[..n])
        }
    }
    impl Seek for Short<'_>{
        fn seek(&mut self,pos:SeekFrom)->io::Result<u64>{ self.0.seek(pos) }
    }
    let ctx=Context::standalone();
    for raw in [tiff(true),tiff(false)] {
        let mut src=Short(Cursor::new(raw.as_slice()));
        let tag=signature(&mut src).unwrap();
        let size=raw.len() as u64;
        let doc=super::open(&mut src,tag,size,Mode::Layers,CAP,&ctx).unwrap().doc;
        assert_eq!(doc.depth,Depth::Sixteen);
        assert_eq!(doc.layers[0].pixels.pixel(1,0),[9*257,3*257,33*257,0]);
        assert_eq!(doc.layers[1].pixels.pixel(0,1),[99,1089,1107,35754]);
        assert_eq!(doc.assets[ORIGINAL_KEY].as_ref(),raw.as_slice());
        assert!(super::open(&mut src,tag,size,Mode::Layers,1024,&ctx).is_err());
    }
}

#[test]
fn malformed_or_excessive_page_chains_do_not_return_a_partial_document(){
    let ctx=Context::standalone();
    for target in [1u32,8,u32::MAX,12]{
        let mut source=tiff(true);
        source[NEXT..NEXT+4].copy_from_slice(&target.to_le_bytes());
        assert!(from_bytes(&source,CAP,&ctx).is_err());
    }
    let mut source=tiff(true);
    source.truncate(source.len()-6);
    assert!(from_bytes(&source,CAP,&ctx).is_err());
    let mut source=tiff(true);
    let next=u32::from_le_bytes(source[NEXT..NEXT+4].try_into().unwrap())as usize;
    // Re-declare only the second page as a large canvas. Its strip is tiny.
    for k in [next+10,next+22]{source[k..k+4].copy_from_slice(&12000u32.to_le_bytes());}
    assert!(from_bytes(&source,CAP,&ctx).is_err());
    assert!(from_bytes(&tiff(true),1024,&ctx).is_err());
}

fn gif_data(count:usize)->Vec<u8>{
    let mut data=vec![];
    {
        let mut encoder=image::codecs::gif::GifEncoder::new(&mut data);
        for i in 0..count{
            let p=image::Rgba([30+i as u8,57,191,255]);
            encoder.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(1,1,p))).unwrap();
        }
    }
    data
}
fn apng()->Vec<u8>{
    let mut data=vec![];
    {
        let mut encoder=png::Encoder::new(&mut data,1,1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_animated(2,0).unwrap();
        let mut writer=encoder.write_header().unwrap();
        writer.write_image_data(&[12,14,16,255]).unwrap();
        writer.write_image_data(&[170,172,174,255]).unwrap();
        writer.finish().unwrap();
    }
    data
}
fn webp()->Vec<u8>{
    use image::{ExtendedColorType,ImageEncoder};
    fn chunk(buf:&mut Vec<u8>,name:&[u8;4],data:&[u8]){
        buf.extend(name);
        buf.extend((data.len()as u32).to_le_bytes());
        buf.extend(data);
        if data.len()%2==1{buf.push(0);}
    }
    let mut out=b"RIFF\0\0\0\0WEBP".to_vec();
    chunk(&mut out,b"VP8X",&[2,0,0,0,0,0,0,0,0,0]);
    chunk(&mut out,b"ANIM",&[0;6]);
    for v in [0,70]{
        let mut image=vec![];
        image::codecs::webp::WebPEncoder::new_lossless(&mut image)
            .write_image(&[v,1,23],1,1,ExtendedColorType::Rgb8).unwrap();
        let mut frame=vec![0;16];
        frame[12]=64;
        frame[15]=2;
        frame.extend_from_slice(&image[12..]);
        chunk(&mut out,b"ANMF",&frame);
    }
    let n=out.len()as u32-8;
    out[4..8].copy_from_slice(&n.to_le_bytes());
    out
}

#[test]
fn static_and_moving_inputs_are_distinct_and_the_source_is_not_discarded(){
    let ctx=Context::standalone();
    let still=from_bytes(&gif_data(1),CAP,&ctx).unwrap();
    assert!(!still.warnings.iter().any(|s|s.contains("动画")));
    assert!(!still.doc.assets.contains_key(ORIGINAL_KEY));
    for (name,data) in [("GIF",gif_data(2)),("APNG",apng()),("WebP",webp())]{
        let imported=from_bytes(&data,CAP,&ctx).unwrap_or_else(|e|panic!("{name} {e}"));
        assert_eq!(imported.doc.assets[ORIGINAL_KEY].as_ref(),&data,"{name}");
        assert!(imported.warnings.iter().any(|s|s.contains("动画时间轴")),"{name}");
        assert_eq!(imported.doc.layers.len(),2);
        let encoded=mousedraw_mds::encode(&imported.doc,3,&ctx).unwrap();
        let reopened=mousedraw_mds::decode_with_limit(&encoded,CAP,&ctx).unwrap();
        assert_eq!(reopened.assets[ORIGINAL_KEY].as_ref(),&data);
    }
    let mut truncated=gif_data(1);
    truncated.pop();
    assert!(from_bytes(&truncated,CAP,&ctx).is_err());
    let mut invalid=webp();
    invalid[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(from_bytes(&invalid,CAP,&ctx).is_err());
}

#[test]
fn inactive_or_oversized_colour_profiles_never_become_rgb_working_spaces(){
    use mousedraw_filters::icc::{MAX_BYTES,Profile,Kind};
    let mut free=CAP;
    let too_big=vec![0;MAX_BYTES+1];
    let (held,note)=bitmap::profile(Some(&too_big),&mut free,false);
    assert!(held.is_none()&&note.is_some());
    assert_eq!(free,CAP);
    let working=Profile::builtin(Kind::Srgb).bytes().unwrap();
    let (held,note)=bitmap::profile(Some(&working),&mut free,false);
    assert!(note.is_none());
    assert_eq!(held.as_deref(),Some(working.as_ref()));
    assert_eq!(free,CAP-working.len());
    let mut print=working.to_vec();
    print[16..20].copy_from_slice(b"CMYK");
    let (held,note)=bitmap::profile(Some(&print),&mut free,false);
    assert!(note.unwrap().contains("RGB"));
    assert_eq!(held.as_deref(),Some(print.as_slice()));
    let mut low=working.len();
    let (held,note)=bitmap::profile(Some(&working),&mut low,false);
    assert!(held.is_none()&&note.is_some());
    assert_eq!(low,working.len());
}

#[test]
fn valid_poster_does_not_hide_broken_later_frame_directories(){
    let ctx=Context::standalone();
    let mut gif=gif_data(2);
    gif.truncate(gif.len()-2);
    assert!(from_bytes(&gif,CAP,&ctx).is_err());
    let mut png=apng();
    let offset=png.windows(4).rposition(|b|b==b"fdAT").unwrap()+4;
    png[offset..offset+4].copy_from_slice(&0u32.to_be_bytes());
    assert!(frames::png(&mut Cursor::new(&png),png.len() as u64,&ctx).is_err());
    assert!(from_bytes(&png,CAP,&ctx).is_err());
    let mut webp=webp();
    let frame=webp.windows(4).rposition(|b|b==b"ANMF").unwrap();
    // The second frame is outside the canvas even though the first is fine.
    webp[frame+8]=1;
    assert!(from_bytes(&webp,CAP,&ctx).is_err());
    webp[frame+8]=0;
    let nested_length=frame+8+16+4;
    webp[nested_length..nested_length+4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(from_bytes(&webp,CAP,&ctx).is_err());
}

#[test]
fn missing_raw_source_budget_never_silently_reports_successful_archiving(){
    let ctx=Context::standalone();
    let mut doc=Document::new(7,5,Depth::Eight).unwrap();
    let mut warnings=vec![];
    let mut dummy=Cursor::new([1u8,2,3]);
    preserve(&mut dummy,3,5,&mut doc,&mut warnings,&ctx).unwrap();
    assert_eq!(dummy.position(),0);
    assert!(warnings.iter().any(|s|s.contains("请另行保留源文件")));
    assert!(doc.assets.is_empty());
    assert!(doc.layers.iter().all(|l|!l.metadata.contains_key("interchange.source")));
    preserve(&mut dummy,3,6,&mut doc,&mut warnings,&ctx).unwrap();
    assert_eq!(doc.assets[ORIGINAL_KEY].as_ref(),&[1u8,2,3]);
}
