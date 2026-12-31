//! Separate actual baked, raw, merged, and mask stream costs.
use super::*;
use std::time::Instant;

fn try_row(raw:&[u8], width:u32, high:bool, level:u8, filter:u8) -> (usize,u128) {
    let stride=width as usize * if high {8} else {4};
    let mut data=Vec::new();
    let start=Instant::now();
    let mut enc=png::Encoder::new(&mut data,width,(raw.len()/stride) as u32);
    enc.set_depth(if high {png::BitDepth::Sixteen} else {png::BitDepth::Eight});
    enc.set_color(png::ColorType::Rgba);
    match filter{
        1=>enc.set_filter(png::Filter::Sub),
        2=>enc.set_filter(png::Filter::Up),
        3=>enc.set_filter(png::Filter::Paeth),
        _=>()
    }
    enc.set_deflate_compression(png::DeflateCompression::Level(level));
    let mut writer=enc.write_header().unwrap();
    let mut stream=writer.stream_writer().unwrap();
    for row in raw.chunks_exact(stride){stream.write_all(row).unwrap();}
    stream.finish().unwrap();
    writer.finish().unwrap();
    let us=start.elapsed().as_micros();
    let mut recovered=vec![0u8;raw.len()];
    let n=png::Decoder::new(Cursor::new(&data)).read_info().unwrap()
        .next_frame(&mut recovered).unwrap().buffer_size();
    assert!(n==raw.len()&&raw==recovered);
    (data.len(),us)
}

#[test]
#[ignore = "synthetic individual layer compression profile"]
fn individual_ora_encoding_parts(){
    for kind in ["mono","rgba","sparse"]{
        let doc=cold::document(kind);
        let mut buf=Cursor::new(Vec::new());
        crate::write_ora(&mut buf,&doc,64<<20,&Context::standalone()).unwrap();
        let mut archive=ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        for index in 0..archive.len(){
            let mut file=archive.by_index(index).unwrap();
            let name=file.name().to_owned();
            if !name.ends_with(".png")||name.starts_with("Thumbnails"){continue;}
            let mut bytes=Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            let mut reader=png::Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
            let mut raw=vec![0;reader.output_buffer_size().unwrap()];
            let info=reader.next_frame(&mut raw).unwrap();
            let high=info.bit_depth==png::BitDepth::Sixteen;
            let line=raw.len()/info.height as usize;
            let mut tests=vec![];
            for (level,filter) in [(6,0),(4,0),(3,0),(1,0),(1,1),(3,1),(6,1),(3,2),(6,2),(3,3),(6,3)] {
                let at=info.height as usize/2*line;
                let sample=try_row(&raw[at..at+line*8],info.width,high,level,filter);
                let (len,us)=try_row(&raw,info.width,high,level,filter);
                tests.push([len,us as usize,sample.0]);
            }
            println!("ora_part {kind} {name} {} {tests:?}",bytes.len());
        }
    }
}
