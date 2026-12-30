//! Synthetic samples only. The fixture writer explicitly packs tag values,
//! predictor bytes and row padding independently of the reader.
use super::*;
use flate2::{Compression,write::ZlibEncoder};
use mousedraw_filters::icc::{Kind,Profile};

const CAP:usize=32<<20;
struct Tiff{
    wh:[u32;2],bits:u16,photo:u16,samples:u16,alpha:u16,float:bool,planar:bool,
    predictor:u16,codec:u16,big:bool,flipped:bool,orientation:u16,
    palette:Vec<u16>,icc:Vec<u8>,tile:Option<[u32;2]>,
}
impl Default for Tiff{
    fn default()->Self{
        Self{wh:[3,1],bits:16,photo:1,samples:1,alpha:0,float:false,planar:false,
            predictor:1,codec:1,big:false,flipped:false,orientation:1,
            palette:vec![],icc:vec![],tile:None}
    }
}
impl Tiff{
    fn short(&self,n:u16)->[u8;2]{if self.big{n.to_be_bytes()}else{n.to_le_bytes()}}
    fn long(&self,n:u32)->[u8;4]{if self.big{n.to_be_bytes()}else{n.to_le_bytes()}}
    fn bytes(&self,chunks:&[Vec<u8>])->Vec<u8>{
        self.bytes_at(chunks,0)
    }
    fn bytes_at(&self,chunks:&[Vec<u8>],base:u32)->Vec<u8>{
        let encoded=chunks.iter().map(|v|{
            if self.codec==8{
                let mut z=ZlibEncoder::new(Vec::new(),Compression::fast());
                z.write_all(v).unwrap();
                return z.finish().unwrap();
            }
            v.clone()
        }).collect::<Vec<_>>();
        let mut fields=std::collections::BTreeMap::new();
        let offset=if self.tile.is_some(){324}else{273};
        for (tag,n) in [(256, self.wh[0]),(257,self.wh[1])]{
            fields.insert(tag,(4u16,1usize,self.long(n).to_vec()));
        }
        for (tag,value) in [(259,self.codec),(262,self.photo),(266,if self.flipped{2}else{1}),
            (274,self.orientation),(277,self.samples),(284,if self.planar{2}else{1}),(296,2),(317,self.predictor)]{
            fields.insert(tag,(3,1,self.short(value).to_vec()));
        }
        for (tag,v) in [(258,self.bits),(339,if self.float{3}else{1})]{
            fields.insert(tag,(3,self.samples as usize,self.short(v).repeat(self.samples as usize)));
        }
        if self.alpha!=0{fields.insert(338,(3,1,self.short(self.alpha).to_vec()));}
        if !self.icc.is_empty(){fields.insert(34675,(7,self.icc.len(),self.icc.clone()));}
        if !self.palette.is_empty(){
            fields.insert(320,(3,self.palette.len(),self.palette.iter().flat_map(|&n|self.short(n)).collect()));
        }
        if let Some([w,h])=self.tile{
            fields.insert(322,(4,1,self.long(w).to_vec()));
            fields.insert(323,(4,1,self.long(h).to_vec()));
        }else{fields.insert(278,(4,1,self.long(self.wh[1]).to_vec()));}
        fields.insert(282,(5,1,[self.long(601),self.long(2)].concat()));
        fields.insert(offset,(4,chunks.len(),vec![0;chunks.len()*4]));
        fields.insert(if self.tile.is_some(){325}else{279},
            (4,chunks.len(),encoded.iter().flat_map(|v|self.long(v.len()as u32)).collect()));
        let mut bytes=if self.big{b"MM\0*".to_vec()}else{b"II*\0".to_vec()};
        bytes.extend(self.long(8));
        bytes.extend(self.short(fields.len()as u16));
        bytes.resize(14+12*fields.len(),0);
        let mut slots=0;
        for (i,(tag,(kind,n,values))) in fields.into_iter().enumerate(){
            let pos=10+12*i;
            bytes[pos..pos+2].copy_from_slice(&self.short(tag));
            bytes[pos+2..pos+4].copy_from_slice(&self.short(kind));
            bytes[pos+4..pos+8].copy_from_slice(&self.long(n as u32));
            let data=if values.len()<=4{
                bytes[pos+8..pos+8+values.len()].copy_from_slice(&values);
                pos+8
            }else{
                let loc=bytes.len();
                bytes[pos+8..pos+12].copy_from_slice(&self.long(base+loc as u32));
                bytes.extend(values);
                if bytes.len()%2==1{bytes.push(0);}
                loc
            };
            if tag==offset{slots=data;}
        }
        for chunk in encoded{
            let n=base+bytes.len()as u32;
            bytes[slots..slots+4].copy_from_slice(&self.long(n));
            slots+=4;
            bytes.extend(chunk);
        }
        bytes
    }
}
fn pack(values:&[u32],bits:u16,reverse:bool)->Vec<u8>{
    let mut data=vec![0;(values.len()*bits as usize).div_ceil(8)];
    for (i,&value) in values.iter().enumerate(){
        for b in 0..bits{
            let bit=i*bits as usize+b as usize;
            let set=(value>>(bits-1-b))&1;
            let pos=if reverse{bit%8}else{7-bit%8};
            data[bit/8]|=(set as u8)<<pos;
        }
    }
    data
}
fn read(source:&[u8])->Result<Imported>{
    crate::from_bytes(source,CAP,&Context::standalone())
}

#[test]
fn packed_integer_rows_keep_all_low_bits_reverse_fill_prediction_and_both_byte_orders(){
    for bits in [1u16,2,4,10,12,14]{
        let peak=(1u32<<bits)-1;
        for flipped in [false,true]{
            let t=Tiff{bits,wh:[3,2],flipped,big:flipped,predictor:2,codec:8,..Default::default()};
            let mut raw=pack(&[0,1,peak-1],bits,flipped);
            raw.extend(pack(&[peak,1,1],bits,flipped));
            let data=t.bytes(&[raw]);
            let doc=read(&data).unwrap().doc;
            assert_eq!(doc.depth,if bits<=8{Depth::Eight}else{Depth::Sixteen});
            assert_eq!(doc.dpi,300.5);
            let p=&doc.layers[0].pixels;
            let step=((65535+peak/2)/peak) as u16;
            assert_eq!(p.pixel(0,0),[0,0,0,65535]);
            assert_eq!(p.pixel(1,0),[step,step,step,65535]);
            assert_eq!(p.pixel(2,0),[65535;4]);
            assert_eq!(p.pixel(0,1),[65535;4]);
            assert_eq!(p.pixel(1,1),[0,0,0,65535]);
            assert_eq!(p.pixel(2,1),[step,step,step,65535]);
        }
    }
}
#[test]
fn associated_gray_removes_coverage_before_white_is_zero_conversion(){
    for big in [true,false]{
        let t=Tiff{samples:2,photo:0,alpha:1,big,..Default::default()};
        let raw=[0u16,0,12345,40000,21,65535].into_iter().flat_map(|n|t.short(n)).collect();
        let doc=read(&t.bytes(&[raw])).unwrap().doc;
        let p=&doc.layers[0].pixels;
        let v=65535-((12345u32*65535+20000)/40000)as u16;
        assert_eq!(p.pixel(0,0),[65535,65535,65535,0]);
        assert_eq!(p.pixel(1,0),[v,v,v,40000]);
        assert_eq!(p.pixel(2,0),[65514,65514,65514,65535]);
    }
}
#[test]
fn floating_differencing_recovers_sample_planes_and_linear_shadows_without_an_eight_bit_step(){
    let pixels=[0.25f32,0.0,0.5,0.5, 1./65536.,0.25,0.5,1., -1.,f32::NAN,2.,1.];
    let mut raw=vec![];
    for i in 0..4{
        for f in pixels{raw.push(f.to_be_bytes()[i]);}
    }
    for i in (4..raw.len()).rev(){raw[i]=raw[i].wrapping_sub(raw[i-4]);}
    for big in [false,true]{
        let t=Tiff{photo:2,bits:32,float:true,alpha:1,samples:4,predictor:3,codec:8,big,..Default::default()};
        let data=t.bytes(std::slice::from_ref(&raw));
        let imported=read(&data).unwrap();
        assert!(imported.warnings.iter().any(|m|m.contains("限幅")));
        let d=imported.doc;
        assert_eq!(d.depth,Depth::Sixteen);
        let p=&d.layers[0].pixels;
        let half=((1.055*0.5f64.powf(1./2.4)-0.055)*65535.).round()as u16;
        assert_eq!(p.pixel(0,0),[half,0,65535,32768]);
        assert_eq!(p.pixel(1,0)[0],13);
        assert_eq!(p.pixel(1,0)[2],half);
        assert_eq!(p.pixel(2,0),[0,0,65535,65535]);
        assert_eq!(d.assets[ORIGINAL_KEY].as_ref(),data.as_slice());
        let ctx=Context::standalone();
        let saved=mousedraw_mds::encode(&d,1,&ctx).unwrap();
        let reopened=mousedraw_mds::decode_with_limit(&saved,CAP,&ctx).unwrap();
        assert_eq!(reopened.layers[0].pixels.pixel(1,0),p.pixel(1,0));
        assert_eq!(reopened.assets,d.assets);
    }
}
#[test]
fn tagged_float_planar_rgb_keeps_source_transfer_alpha_hidden_channels_and_profile(){
    let profile=Profile::builtin(Kind::Srgb).bytes().unwrap();
    for big in [false,true]{
        let t=Tiff{photo:2,bits:32,float:true,alpha:2,planar:true,big,samples:4,icc:profile.to_vec(),..Default::default()};
        let chunks=[[0.5f32,1.,0.],[0.25,0.,1.],[1.,0.,1.],[0.,0.75,1.]].map(
            |plane|plane.into_iter().flat_map(|n|t.long(n.to_bits())).collect());
        let d=read(&t.bytes(&chunks)).unwrap().doc;
        let p=&d.layers[0].pixels;
        assert_eq!(p.pixel(0,0),[32768,16384,65535,0]);
        assert_eq!(p.pixel(1,0),[65535,0,0,49151]);
        assert_eq!(d.assets[ICC_KEY],profile);
    }
}
#[test]
fn tile_padding_is_not_paint_and_all_eight_orientations_match_the_corresponding_corner(){
    for orientation in 1..=8{
        let t=Tiff{wh:[3,2],tile:Some([2,2]),bits:8,orientation,..Default::default()};
        let data=t.bytes(&[vec![1,2,4,5],vec![3,99,6,98]]);
        let d=read(&data).unwrap().doc;
        let expected:[u16;6]=match orientation{
            1=>[1,2,3,4,5,6],2=>[3,2,1,6,5,4],3=>[6,5,4,3,2,1],4=>[4,5,6,1,2,3],
            5=>[1,4,2,5,3,6],6=>[4,1,5,2,6,3],7=>[6,3,5,2,4,1],_=>[3,6,2,5,1,4],
        };
        assert_eq!(d.dimensions(),if orientation<5{[3,2]}else{[2,3]});
        for (i,v) in expected.into_iter().enumerate(){
            let x=i as u32%d.width;
            let y=i as u32/d.width;
            assert_eq!(d.layers[0].pixels.pixel(x,y)[0],v*257,"orientation {orientation}, pixel {i}");
        }
    }
}
#[test]
fn sixteen_bit_palette_and_packbits_preserve_exact_colour(){
    let t=Tiff{bits:2,photo:3,codec:32773,
        palette:vec![5,50,500,5000,6,60,600,6000,7,70,700,7000],..Default::default()};
    let d=read(&t.bytes(&[vec![0,0b0011_0100]])).unwrap().doc;
    assert_eq!(d.depth,Depth::Sixteen);
    let p=&d.layers[0].pixels;
    assert_eq!(p.pixel(0,0),[5,6,7,65535]);
    assert_eq!(p.pixel(1,0),[5000,6000,7000,65535]);
    assert_eq!(p.pixel(2,0),[50,60,70,65535]);
    let t=Tiff{bits:8,codec:32773,..Default::default()};
    assert!(read(&t.bytes(&[vec![253,42]])).is_err());
}
#[test]
fn lzw_early_width_switch_and_next_entry_special_case(){
    let t=Tiff{bits:8,codec:5,..Default::default()};
    let raw=pack(&[256,65,258,257],9,false);
    let d=read(&t.bytes(&[raw])).unwrap().doc;
    assert_eq!(d.layers[0].pixels.pixel(2,0)[0],65*257);
    let mut encoded=Vec::<u8>::new();
    let mut at=0usize;
    for (index,code) in std::iter::once(256u32).chain((0..300).map(|v|v%256)).chain([257]).enumerate(){
        let width=if index<=254{9}else{10};
        for bit in (0..width).rev(){
            if at.is_multiple_of(8){encoded.push(0);}
            encoded[at/8]|=(((code>>bit)&1)as u8)<<(7-at%8);
            at+=1;
        }
    }
    let t=Tiff{wh:[300,1],..t};
    let d=read(&t.bytes(&[encoded])).unwrap().doc;
    for x in 0..300u32{assert_eq!(d.layers[0].pixels.pixel(x,0)[0],(x%256)as u16*257);}
}
#[test]
fn malformed_prediction_and_unbounded_expansion_do_not_produce_an_import(){
    let t=Tiff{bits:32,float:true,predictor:2,..Default::default()};
    assert!(read(&t.bytes(&[vec![0;12]])).is_err());
    let t=Tiff{bits:16,codec:8,..Default::default()};
    for n in [5,7]{assert!(read(&t.bytes(&[vec![0;n]])).is_err());}
    let mut source=t.bytes(&[vec![0;6]]);
    let end=source.len()-1;
    source[end]^=0x40;
    assert!(read(&source).is_err());
    let t=Tiff{tile:Some([65536,65536]),codec:8,..Default::default()};
    assert!(read(&t.bytes(&[vec![0;16]])).is_err());
}

#[test]
fn mixed_page_precision_profiles_and_unassociated_alpha_survive_document_save(){
    for big in [false,true]{
        let profile=Profile::builtin(Kind::Srgb).bytes().unwrap();
        let base=Tiff{photo:2,bits:8,samples:3,big,icc:profile.to_vec(),..Default::default()};
        let mut source=base.bytes(&[vec![7,0,99,34,12,23,0,255,3]]);
        if source.len()%2==1{source.push(0);}
        let at=source.len() as u32;
        let count=[source[8],source[9]];
        let fields=if big{u16::from_be_bytes(count)}else{u16::from_le_bytes(count)};
        let next=10+12*fields as usize;
        source[next..next+4].copy_from_slice(&base.long(at+8));
        let second=Tiff{photo:2,samples:4,alpha:2,big,bits:32,float:true,orientation:8,
            codec:8,icc:profile.to_vec(),..Default::default()};
        let pixels=[0.125f32,0.,1.,0., 0.,0.,0.,1., 1.,0.5,0.,0.375];
        let raw=pixels.into_iter().flat_map(|f|second.long(f.to_bits())).collect();
        source.extend(second.bytes_at(&[raw],at));
        let import=read(&source).unwrap();
        let d=import.doc;
        assert_eq!(d.assets.len(),2);
        assert_eq!(d.assets[ICC_KEY],profile);
        assert_eq!(d.assets[ORIGINAL_KEY].as_ref(),source.as_slice());
        assert_eq!(d.depth,Depth::Sixteen);
        assert_eq!(d.dimensions(),[3,3]);
        assert_eq!(d.dpi,300.5);
        assert!(d.layers[0].visible&&!d.layers[1].visible);
        assert_eq!(d.layers[0].pixels.pixel(0,0),[7*257,0,99*257,65535]);
        assert_eq!(d.layers[1].pixels.pixel(0,0),[65535,32768,0,24576]);
        assert_eq!(d.layers[1].pixels.pixel(0,2),[8192,0,65535,0]);
        let ctx=Context::standalone();
        let saved=mousedraw_mds::encode(&d,1,&ctx).unwrap();
        let reopened=mousedraw_mds::decode_with_limit(&saved,CAP,&ctx).unwrap();
        assert_eq!(reopened.layers[1].metadata,d.layers[1].metadata);
        assert_eq!(reopened.layers[1].pixels.pixel(0,2),[8192,0,65535,0]);
        assert_eq!(reopened.assets,d.assets);
    }
}

#[test]
fn planar_prediction_never_crosses_tiles_rows_or_transpose_bands(){
    let [w,h]=[259u32,135];
    let [tw,th]=[128u32,96];
    let t=Tiff{wh:[w,h],tile:Some([tw,th]),bits:16,photo:2,samples:4,alpha:2,
        orientation:7,predictor:2,planar:true,codec:8,..Default::default()};
    let sample=|x:u32,y:u32|[
        (x*3001+y*127) as u16,(x+y*5)as u16,(x*79+y*3)as u16,
        if x.is_multiple_of(17){0}else{(x+y*569)as u16}
    ];
    let mut pieces=vec![];
    for p in 0..4{
        for ty in 0..h.div_ceil(th){
            for tx in 0..w.div_ceil(tw){
                let mut raw=Vec::new();
                for y in 0..th{
                    let mut prev=0u16;
                    for x in 0..tw{
                        let v=sample(tx*tw+x,ty*th+y)[p];
                        raw.extend(t.short(v.wrapping_sub(prev)));
                        prev=v;
                    }
                }
                pieces.push(raw);
            }
        }
    }
    let d=read(&t.bytes(&pieces)).unwrap().doc;
    assert_eq!(d.dimensions(),[h,w]);
    let result=&d.layers[0].pixels;
    for y in 0..h{
        for x in 0..w{
            assert_eq!(result.pixel(h-1-y,w-1-x),sample(x,y),"x={x} y={y}");
        }
    }
}

/// A synthetic monitor with a single linear tone curve. No embedded
/// description, calibration data or external profile file is needed.
fn gray_profile()->Vec<u8>{
    let mut bytes=Profile::builtin(Kind::Srgb).bytes().unwrap()[..128].to_vec();
    bytes[12..24].copy_from_slice(b"mntrGRAYXYZ ");
    bytes[84..100].fill(0);
    bytes.extend(2u32.to_be_bytes());
    for (tag,offset,size) in [(b"wtpt",156u32,20u32),(b"kTRC",176,14)]{
        bytes.extend(tag);
        bytes.extend(offset.to_be_bytes());
        bytes.extend(size.to_be_bytes());
    }
    bytes.extend(b"XYZ \0\0\0\0");
    for v in [63190u32,65536,54061]{bytes.extend(v.to_be_bytes());}
    bytes.extend(b"curv\0\0\0\0");
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(256u16.to_be_bytes());
    bytes.extend([0,0]);
    let n=bytes.len()as u32;
    bytes[0..4].copy_from_slice(&n.to_be_bytes());
    bytes
}

#[test]
fn monochrome_transfer_applies_to_colour_and_never_to_coverage(){
    let mut t=Tiff{samples:2,alpha:2,icc:gray_profile(),..Default::default()};
    let raw=[0u16,0,16384,12345,65535,65535].into_iter().flat_map(|n|t.short(n)).collect();
    let d=read(&t.bytes(std::slice::from_ref(&raw))).unwrap();
    assert!(d.warnings.iter().any(|m|m==GRAY),"{:?}",d.warnings);
    assert!(!d.doc.assets.contains_key(ICC_KEY));
    assert_eq!(d.doc.assets["interchange.profile.1"].as_ref(),t.icc.as_slice());
    let p=&d.doc.layers[0].pixels;
    let [r,g,b,a]=p.pixel(1,0);
    assert_eq!(r,g);
    assert_eq!(g,b);
    assert!(r.abs_diff(word(encode_srgb(16384./65535.)))<=8,"gray transfer produced {r}");
    assert_eq!(a,12345);
    // An invalid tag extent is passive data. It cannot select a colour
    // transform, and the original samples remain editable.
    t.icc[148..152].copy_from_slice(&u32::MAX.to_be_bytes());
    let invalid=read(&t.bytes(&[raw])).unwrap();
    assert!(invalid.warnings.iter().all(|m|m!=GRAY));
    assert!(!invalid.doc.assets.contains_key(ICC_KEY));
    assert_eq!(invalid.doc.layers[0].pixels.pixel(1,0),[16384,16384,16384,12345]);
}

#[test]
fn repeat_references_charge_the_whole_file_even_when_padded_samples_are_discarded(){
    let ctx=Context::standalone();
    let t=Tiff{wh:[1,1],tile:Some([64,64]),codec:8,..Default::default()};
    let source=t.bytes(&[vec![0;64*64*2]]);
    let mut input=Cursor::new(&source);
    let tag=signature(&mut input).unwrap();
    for limit in 0..3{
        let mut scope=Scope::new(source.len()as u64);
        match limit{
            0=>scope.expanded=64*64*2,
            1=>scope.chunks=1,
            _=>scope.packed=source.len()as u64,
        }
        let mut free=CAP;
        let plan=directory::layout(&mut input,tag,&mut scope,&mut free,&ctx).unwrap();
        assert_eq!(plan.size,[1,1]);
        assert_eq!(plan.block,[64,64]);
        if limit==2{scope.packed=u64::from(plan.lengths[0])-1;}
        let error=directory::layout(&mut input,tag,&mut scope,&mut free,&ctx);
        assert!(matches!(error,Err(ref m)if m==LIMIT));
    }
}
