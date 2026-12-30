use super::*;

const BUDGET:usize=8<<20;
fn input(format:Format,data:&[u8])->Result<Bitmap>{
    decode(format,data,BUDGET,&Context::standalone())
}
fn packed(w:i32,h:i32,bits:u8,header:usize,compression:u32)->Vec<u8>{
    let mut out=vec![0;header];
    put(&mut out,0,header as u32);
    put(&mut out,4,w as u32);
    put(&mut out,8,h as u32);
    out[12]=1;out[14]=bits;
    put(&mut out,16,compression);
    out
}

#[test]
fn png_is_lossless_even_for_hidden_rgb_and_non_byte_samples_across_tiles(){
    let mut pixels=Tiles::default();
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let color=if depth==Depth::Sixteen{[1,32767,63999,65534]}else{[257,32639,63993,65535]};
        pixels.row_mut(0,0,131)[0]=[65535,257,0,0];
        pixels.row_mut(128,2,131)[2]=color;
        let data=encode(Format::Png,[131,3],depth,&pixels,BUDGET,&ctx).unwrap();
        let decoded=input(Format::Png,&data).unwrap();
        assert_eq!(decoded.depth,depth);
        assert_eq!(decoded.size,[131,3]);
        assert_eq!(decoded.pixels.pixel(0,0),[65535,257,0,0]);
        assert_eq!(decoded.pixels.pixel(130,2),color);
        assert_eq!(decoded.pixels.pixel(127,1),[0;4]);
        assert!(decoded.warnings.is_empty());
        assert!(input(Format::DibV5,&data).is_err());
        let mut huge=data;
        huge[16..20].copy_from_slice(&65536u32.to_be_bytes());
        huge[20..24].copy_from_slice(&65536u32.to_be_bytes());
        assert!(matches!(input(Format::Png,&huge),Err(e) if e==LIMIT));
    }
}

#[test]
fn v5_makes_straight_alpha_explicit_legacy_output_handles_stride_and_white_matte(){
    let mut pixels=Tiles::default();
    let ctx=Context::standalone();
    pixels.row_mut(0,0,1)[0]=[65535,0,0,32896];
    pixels.row_mut(0,1,1)[0]=[0,65535,0,0];
    let modern=encode(Format::DibV5,[1,2],Depth::Eight,&pixels,BUDGET,&ctx).unwrap();
    assert_eq!(modern.len(),124+8);
    assert_eq!(&modern[124..],&[0,255,0,0,0,0,255,128]);
    assert_eq!(long(&modern,52).unwrap(),0xff000000);
    assert_eq!(long(&modern,56).unwrap(),SRGB);
    for format in [Format::Dib,Format::DibV5]{
        let decoded=input(format,&modern).unwrap();
        assert_eq!(decoded.pixels.pixel(0,0),pixels.pixel(0,0));
        assert_eq!(decoded.pixels.pixel(0,1),pixels.pixel(0,1));
    }
    let legacy=encode(Format::Dib,[1,2],Depth::Eight,&pixels,BUDGET,&ctx).unwrap();
    assert_eq!(legacy.len(),40+8);
    assert_eq!(&legacy[40..],&[255,255,255,0,127,127,255,0]);
    let decoded=input(Format::Dib,&legacy).unwrap();
    assert_eq!(decoded.pixels.pixel(0,0),[65535,32639,32639,65535]);
    assert_eq!(decoded.pixels.pixel(0,1),[65535;4]);
    assert!(input(Format::Png,&legacy).is_err());
    assert!(input(Format::DibV5,&legacy).is_err());
    for n in 0..modern.len(){assert!(input(Format::DibV5,&modern[..n]).is_err());}
}

#[test]
fn top_down_bgrx_has_no_implicit_alpha_and_palette_indices_are_checked(){
    let mut data=packed(1,-2,32,40,0);
    data.extend([10,20,30,0,50,60,70,17]);
    let decoded=input(Format::Dib,&data).unwrap();
    assert_eq!(decoded.pixels.pixel(0,0),[30*257,20*257,10*257,65535]);
    assert_eq!(decoded.pixels.pixel(0,1),[70*257,60*257,50*257,65535]);
    for (bits,indices) in [(1,[0x80,0,0,0]),(4,[0x10,0,0,0]),(8,[1,0,0,0])]{
        let mut palette=packed(2,1,bits,40,0);
        put(&mut palette,32,2);
        palette.extend([0,0,255,0,255,0,0,0]);
        palette.extend(indices);
        let decoded=input(Format::Dib,&palette).unwrap();
        assert_eq!(decoded.pixels.pixel(0,0),[0,0,65535,65535]);
        assert_eq!(decoded.pixels.pixel(1,0),[65535,0,0,65535]);
        if bits!=1{
            palette[48]=255;
            assert!(input(Format::Dib,&palette).is_err());
        }
    }
}

#[test]
fn explicit_fields_rescale_samples_and_refuse_overlap_or_noncontiguous_bits(){
    let mut data=packed(2,1,16,40,3);
    for v in [0xf800u32,0x7e0,31]{data.extend(v.to_le_bytes());}
    data.extend([0,248,224,7]);
    let decoded=input(Format::Dib,&data).unwrap();
    assert_eq!(decoded.pixels.pixel(0,0),[65535,0,0,65535]);
    assert_eq!(decoded.pixels.pixel(1,0),[0,65535,0,65535]);
    for bad in [0,0xffe0,0x17,0x1_0000]{
        put(&mut data,48,bad);
        assert!(input(Format::Dib,&data).is_err());
    }
    let mut hdr=packed(1,1,32,124,3);
    for (i,v) in [0x3ffu32,0xffc00,0x3ff00000,0xc0000000].into_iter().enumerate(){
        put(&mut hdr,40+4*i,v);
    }
    hdr.extend((0x80000000u32+1).to_le_bytes());
    let wide=input(Format::DibV5,&hdr).unwrap();
    assert_eq!(wide.depth,Depth::Sixteen);
    assert_eq!(wide.pixels.pixel(0,0),[64,0,0,43690]);
}

#[test]
fn malformed_offsets_external_profiles_and_memory_overruns_keep_the_caller_in_control(){
    let mut data=packed(1,-1,24,124,0);
    data.extend([1,2,3,0]);
    assert!(input(Format::DibV5,&data).is_ok());
    for (offset,value) in [(4,u32::MAX),(8,i32::MIN as u32),(12,0),(16,4),(20,80),
        (32,u32::MAX),(56,LINKED),(56,EMBEDDED),(112,120),(116,u32::MAX)]{
        let mut bad=data.clone();
        put(&mut bad,offset,value);
        assert!(input(Format::DibV5,&bad).is_err(),"{offset}");
    }
    let ctx=Context::standalone();
    let pixels=Tiles::default();
    for format in [Format::Png,Format::DibV5,Format::Dib]{
        assert!(decode(format,&data,1,&ctx).is_err());
        assert!(encode(format,[1,1],Depth::Eight,&pixels,1,&ctx).is_err());
        assert!(encode(format,[65536,65536],Depth::Eight,&pixels,BUDGET,&ctx).is_err());
    }
    assert!(encode(Format::DibV5,[4096,4096],Depth::Eight,&pixels,BUDGET,&ctx).is_err());
    let mut out=Sink{data:Vec::new(),cap:3};
    out.write_all(&[1,2]).unwrap();
    assert!(out.write_all(&[3,4]).is_err());
    assert_eq!(out.data,[1,2]);
}
