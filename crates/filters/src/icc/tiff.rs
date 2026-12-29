//! Uncompressed 16-bit separated TIFF. The complete header is assembled
//! before the first byte is emitted so the row stream needs no full bitmap.
use super::*;
use std::io::Write;
use mousedraw_canvas::mul;

fn align(n:usize)->usize{(n+3)&!3}
fn table(v:&[u32])->Vec<u8>{v.iter().flat_map(|n|n.to_le_bytes()).collect()}
fn directory(size:Coord,dpi:f32,alpha:bool,profile:&[u8])->Result<Vec<u8>,String>{
    let [width,height]=size;
    let planes=if alpha{5}else{4};
    let stride=width*planes*2;
    let rows=((1<<20)/stride).clamp(1,64).min(height);
    let n=height.div_ceil(rows);
    let count:u16=if alpha{18}else{17};
    let first=8;let payload=align(first+2+count as usize*12+4);
    let bits=payload;
    let dots=bits+align(planes as usize*2);
    let icc=dots+8;
    let starts=icc+align(profile.len());
    let lengths=starts+n as usize*4;
    let data=lengths+n as usize*4;
    if data as u64+stride as u64*height as u64>u32::MAX as u64{
        return Err("分色 TIFF 超过 4 GiB，请缩小原稿后再导出".into())
    }
    let mut bytes=Vec::with_capacity(data);
    bytes.extend_from_slice(&[b'I',b'I',42,0,8,0,0,0]);
    bytes.extend_from_slice(&count.to_le_bytes());
    let mut field=|id:u16,format:u16,n:u32,v:u32|{
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&format.to_le_bytes());
        bytes.extend_from_slice(&n.to_le_bytes());
        bytes.extend_from_slice(&v.to_le_bytes());
    };
    field(256,4,1,width);
    field(257,4,1,height);
    field(258,3,planes,bits as u32);
    field(259,3,1,1);
    field(262,3,1,5);
    field(273,4,n,if n==1{data as u32}else{starts as u32});
    field(274,3,1,1);
    field(277,3,1,planes);
    field(278,4,1,rows);
    field(279,4,n,if n==1{height*stride}else{lengths as u32});
    field(282,5,1,dots as u32);
    field(283,5,1,dots as u32);
    field(284,3,1,1);
    field(296,3,1,2);
    field(332,3,1,1);
    field(334,3,1,4);
    if alpha{field(338,3,1,2)}
    field(34675,7,profile.len() as u32,icc as u32);
    bytes.resize(bits,0);
    for _ in 0..planes{bytes.extend_from_slice(&16u16.to_le_bytes())}
    bytes.resize(dots,0);
    bytes.extend_from_slice(&table(&[((dpi*1000.).round() as u32).max(1),1000]));
    bytes.extend_from_slice(profile);
    bytes.resize(starts,0);
    for i in 0..n{bytes.extend_from_slice(&(data as u32+i*rows*stride).to_le_bytes())}
    for i in 0..n{bytes.extend_from_slice(&(stride*rows.min(height-i*rows)).to_le_bytes())}
    Ok(bytes)
}
fn stream<W:Write>(mut sink:W,d:&Document,profile:&[u8],alpha:bool,ctx:&Context,
    mut separate:impl FnMut(&[[u16;3]],&mut [[u16;4]])->Result<(),String>)->Result<(),String>{
    let header=directory(d.dimensions(),d.dpi,alpha,profile)?;
    sink.write_all(&header).map_err(|e|e.to_string())?;
    drop(header);
    let width=d.width as usize;
    let mut input=vec![[0;3];width];
    let mut output=vec![[0;4];width];
    let mut coverage=vec![0; width];
    let mut data=Vec::with_capacity(width*10);
    let pixels=&d.active_layer().pixels;
    for y in 0..d.height{
        ctx.checkpoint()?;
        let mut i=0;
        for x in (0..d.width).step_by(mousedraw_canvas::SIDE){
            for &[r,g,b,a] in pixels.row(x,y,d.width){
                input[i]=if alpha{[r,g,b]}else{[r,g,b].map(|c|!mul(!c,a))};
                coverage[i]=a;
                i+=1;
            }
        }
        separate(&input,&mut output)?;
        data.clear();
        for (k,channels) in output.iter().enumerate(){
            for value in channels{data.extend_from_slice(&value.to_le_bytes())}
            if alpha{data.extend_from_slice(&coverage[k].to_le_bytes())}
        }
        sink.write_all(&data).map_err(|e|e.to_string())?;
    }
    ctx.checkpoint()?;
    sink.flush().map_err(|e|e.to_string())
}
/// Export the active developed raster in document RGB. A valid bidirectional
/// print profile is mandatory. Only on-screen proofing may use an estimate.
pub fn write_cmyk<W:Write>(sink:W,d:&Document,settings:&Settings,alpha:bool,ctx:&Context)->Result<(),String>{
    ctx.checkpoint()?;
    d.validate()?;
    let ink=Separation::new(settings)?;
    let profile=settings.target.bytes()?;
    stream(sink,d,&profile,alpha,ctx,|values,output|ink.apply(values,output))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn separated_rows_never_place_coverage_in_the_black_channel(){
        let ctx=Context::standalone();
        let mut doc=Document::new(2,1,Depth::Sixteen).unwrap();
        doc.active_mut().pixels.row_mut(0,0,2)[0]=[3,17,99,17923];
        let profile=[7u8;157];
        for alpha in [true,false]{
            let mut data=vec![];
            stream(&mut data,&doc,&profile,alpha,&ctx,|input,out|{
                for (p,&[r,g,b]) in out.iter_mut().zip(input){*p=[r,g,b,49172]}
                Ok(())
            }).unwrap();
            let read=|pos:usize|u16::from_le_bytes([data[pos],data[pos+1]]);
            let count=read(8) as usize;
            let mut tags=std::collections::BTreeMap::new();
            for i in 0..count{
                let at=10+i*12;tags.insert(read(at),u32::from_le_bytes(data[at+8..at+12].try_into().unwrap()) as usize);
            }
            assert_eq!(tags[&262],5);assert_eq!(tags[&334],4);
            assert_eq!(tags.get(&338).copied(),alpha.then_some(2));
            assert_eq!(&data[tags[&34675]..tags[&34675]+157],profile.as_slice());
            let start=tags[&273];assert_eq!(start+tags[&279],data.len());
            assert_eq!(read(start+6),49172);
            if alpha{assert_eq!(read(start+8),17923);assert_eq!(read(start),3)}
            else{assert_eq!(read(start+8),65535)}
        }
        assert!(write_cmyk(vec![],&doc,&Settings::default(),true,&ctx).is_err());
        assert!(directory([65536,65536],300.,true,&profile).is_err());
    }
}
