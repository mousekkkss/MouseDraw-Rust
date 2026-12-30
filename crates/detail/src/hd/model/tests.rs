use super::*;

fn var(mut n:u64,dst:&mut Vec<u8>){
    while n>=128{dst.push((n as u8)|128);n>>=7;}
    dst.push(n as u8);
}
fn block(key:u32,raw:&[u8],dst:&mut Vec<u8>){
    var(u64::from(key)*8+2,dst);var(raw.len()as u64,dst);dst.extend_from_slice(raw);
}
fn tensor(name:&str,dims:&[usize],first:f32,packed:bool)->Vec<u8>{
    let mut data=vec![16,10];
    let mut shape=Vec::new();
    for &d in dims{
        if !packed{shape.push(8);}
        var(d as u64,&mut shape);
    }
    if packed{block(1,&shape,&mut data);}else{data.extend(shape);}
    block(8,name.as_bytes(),&mut data);
    let mut raw=vec![0u8;dims.iter().product::<usize>()*2];
    raw[..2].copy_from_slice(&f16::from_f32(first).to_le_bytes());
    block(9,&raw,&mut data);
    data
}
#[test]
fn bounded_wire_decoder_rejects_invalid_fields_and_external_locations(){
    for sample in [&[0u8][..],&[0x0a,1],&[0x08,128],&[0x80;12],&[0x0c],&[0x10,0xff,0xff,0xff]]{
        assert!(fields(sample,|_|Ok(())).is_err());
    }
    let mut t=tensor("x",&[2,4],1.,true);
    t.extend([112,1]);
    assert!(matches!(Tensor::parse(&t),Err(msg) if msg==EXT));
    let mut t=tensor("x",&[],1.,false);
    block(13,b"external",&mut t);
    assert!(Tensor::parse(&t).is_err());
    let mut t=tensor("x",&[],1.,false);
    block(8,b"duplicate",&mut t);
    assert!(Tensor::parse(&t).is_err());
    let t=tensor("x",&[],f32::NAN,false);
    let (_,parsed)=Tensor::parse(&t).unwrap();
    assert!(parsed.value(0).is_err());
    let ctx=Context::standalone();
    assert!(Local::open(b"model",1,&ctx).is_err());
    assert!(Local::open(b"unrelated",96<<20,&ctx).is_err());
}

#[test]
fn self_contained_synthetic_initializer_import_maps_rgb_and_dense_channels(){
    let mut graph=Vec::new();
    for (idx,(prefix,i,o)) in spec().into_iter().enumerate(){
        let mut node=Vec::new();
        block(4,b"Conv",&mut node);
        block(1,&node,&mut graph);
        let kernel=tensor(&format!("{prefix}.weight"),&[o,i,3,3],0.125,idx%2==0);
        let bias=tensor(&format!("{prefix}.bias"),&[o],-0.75,idx%2!=0);
        block(5,&kernel,&mut graph);
        block(5,&bias,&mut graph);
    }
    let scalar=tensor("val_4",&[],0.2,false);
    block(5,&scalar,&mut graph);
    let mut bytes=Vec::new();
    block(7,&graph,&mut bytes);
    drop(graph);
    let ctx=Context::standalone();
    assert!(parse(&bytes,32<<20,&ctx).is_err());
    let w=parse(&bytes,100<<20,&ctx).unwrap();
    assert_eq!(w.layers.len(),96);
    assert_eq!(w.gain,f16::from_f32(0.2).to_f32());
    for c in &w.layers{
        assert_eq!(w.values[c.kernel as usize],[0.125,0.,0.,0.]);
        assert_eq!(w.values[c.bias as usize],[-0.75,0.,0.,0.]);
        assert_eq!(c.bias-c.kernel,c.inputs*4*9*c.outputs);
    }
    assert_eq!(w.layers[0].inputs,1);
    assert_eq!(w.layers[5].inputs,48);
    assert_eq!(w.layers[95].outputs,1);
    bytes.pop();
    assert!(parse(&bytes,100<<20,&ctx).is_err());
}
