//! Lossless scratch alternatives for channel layouts that are inexpensive
//! to decode but hard for a general byte compressor. All probes use the
//! exact little-endian source. No document format or depth flag is involved.
use super::*;

#[inline]
fn exact_byte(pair: &[u8]) -> bool { pair[0] == pair[1] }

pub(super) fn pack(raw: &[u8], dst: &mut Vec<u8>, limit: usize) -> Option<(Encoding,usize)> {
    use Encoding::*;
    if limit <= 7 + PIXELS || raw.len()!=BYTES { return None; }
    let src: &[[u8;8]] = bytemuck::cast_slice(raw);
    let first = src[0];
    // A constant pigment may use transparent black outside the painted
    // stroke. Mixing hidden colored pixels and clear zeros must never
    // disappear during reconstruction.
    let clear = [0u8;8];
    let color = if first==clear {src.iter().find(|&&p|p!=clear)?} else {&first};
    let rgb = &color[..6];
    let fixed = src.iter().all(|p|p[..6]==*rgb);
    if fixed || src.iter().all(|p|*p==clear || (p[..6]==*rgb && p[6..]!=[0,0])) {
        let alpha8 = src.iter().all(|p|p[6]==p[7]);
        let n = 7 + PIXELS * if alpha8 {1} else {2};
        if n >= limit || !workspace(dst, n) { return None; }
        dst[..6].copy_from_slice(rgb);
        dst[6]=u8::from(!fixed);
        if alpha8 {
            for (to,p) in dst[7..n].iter_mut().zip(src) { *to=p[6]; }
            return Some((Tint8,n));
        }
        for (to,p) in dst[7..n].chunks_exact_mut(2).zip(src) {to.copy_from_slice(&p[6..]);}
        return Some((Tint16,n));
    }
    if limit<=2+3*PIXELS {return None;}
    if src.iter().all(|p|p[6..]==first[6..]) {
        let byte=src.iter().all(|p|p[..6].chunks_exact(2).all(exact_byte));
        let n=2+PIXELS*if byte {3} else {6};
        if n >= limit || !workspace(dst, n) { return None; }
        dst[..2].copy_from_slice(&first[6..]);
        if byte {
            for (to,p) in dst[2..n].chunks_exact_mut(3).zip(src) {
                to.copy_from_slice(&[p[0],p[2],p[4]]);
            }
            return Some((Rgb8,n));
        }
        // Separate 32- and 16-bit runs instead of interleaving six-byte
        // records. Both streams remain naturally aligned in the common case.
        dst[n-2..n].copy_from_slice(&first[6..]);
        let (rg,b) = dst[..n-2].split_at_mut(PIXELS*4);
        for ((a,d), p) in rg.chunks_exact_mut(4).zip(b.chunks_exact_mut(2)).zip(src) {
            a.copy_from_slice(&p[..4]);
            d.copy_from_slice(&p[4..6]);
        }
        return Some((Rgb16,n));
    }
    let n=4*PIXELS;
    if n<limit && raw[..16].chunks_exact(2).all(exact_byte) {
        #[cfg(target_endian="little")]
        if let (Ok(pairs), Ok(words)) = (bytemuck::try_cast_slice::<u8,u64>(raw),
                                        bytemuck::try_cast_slice::<u8,u16>(raw)) {
            let mismatch=pairs.iter().fold(0u64,|v,&word|v | (word ^ (word>>8)));
            if mismatch & 0x00ff_00ff_00ff_00ff != 0 || !workspace(dst, n) { return None; }
            for (to,&v) in dst[..n].iter_mut().zip(words){*to=v as u8;}
            return Some((Rgba8,n));
        }
        if !raw.chunks_exact(2).all(exact_byte) || !workspace(dst, n) {return None;}
        for (to,p) in dst[..n].iter_mut().zip(raw.chunks_exact(2)) {*to=p[0];}
        return Some((Rgba8,n));
    }
    None
}

pub(super) fn expand(encoding: Encoding, data: &[u8], raw: &mut [u8]) -> Result<(),String> {
    use Encoding::*;
    if raw.len()!=BYTES {return Err(BAD.into());}
    // Aligned byte expansion can use packed u16 lanes. The unaligned or
    // big-endian path below accepts exactly the same little-endian bytes.
    #[cfg(target_endian="little")]
    if encoding==Rgba8 && data.len()==4*PIXELS
        && let Ok(words)=bytemuck::try_cast_slice_mut::<u8,u16>(raw)
    {
        for (word,&v) in words.iter_mut().zip(data) { *word=u16::from(v)*257; }
        return Ok(());
    }
    let out:&mut [[u8;8]]=bytemuck::cast_slice_mut(raw);
    match encoding {
        Rgba8 if data.len()==4*PIXELS => {
            for (to,&v) in raw.chunks_exact_mut(2).zip(data) {to.fill(v);}
        }
        Rgb8 if data.len()==2+3*PIXELS => {
            let [a,b]=[data[0],data[1]];
            for (to,p) in out.iter_mut().zip(data[2..].chunks_exact(3)) {
                *to=[p[0],p[0],p[1],p[1],p[2],p[2],a,b];
            }
        }
        Rgb16 if data.len()==2+6*PIXELS => {
            let end=data.len()-2;
            let (rg,blue)=data[..end].split_at(PIXELS*4);
            let [a,b]=[data[end],data[end+1]];
            #[cfg(target_endian="little")]
            if let (Ok(words),Ok(low),Ok(high)) = (
                bytemuck::try_cast_slice_mut::<[u8;8],u64>(out),
                bytemuck::try_cast_slice::<u8,u32>(rg),
                bytemuck::try_cast_slice::<u8,u16>(blue),
            ) {
                let mask=u64::from(u16::from_le_bytes([a,b]))<<48;
                for ((to,&u),&v) in words.iter_mut().zip(low).zip(high) {
                    *to=mask | u64::from(u) | (u64::from(v)<<32);
                }
                return Ok(());
            }
            for ((to,p),q) in out.iter_mut().zip(rg.chunks_exact(4)).zip(blue.chunks_exact(2)) {
                *to=[p[0],p[1],p[2],p[3],q[0],q[1],a,b];
            }
        }
        Tint8 | Tint16 => {
            let len=if encoding==Tint8{1}else{2};
            if data.len()!=7+len*PIXELS || data[6]>1 {return Err(BAD.into());}
            for (to,p) in out.iter_mut().zip(data[7..].chunks_exact(len)) {
                let [a,b]=[p[0],p[len-1]];
                if data[6]!=0 && a==0 && b==0 {*to=[0;8];}
                else {
                    to[..6].copy_from_slice(&data[..6]);
                    to[6]=a;
                    to[7]=b;
                }
            }
        }
        _=>return Err(BAD.into()),
    }
    Ok(())
}

#[test]
fn packed_layouts_are_exact_and_reject_a_short_payload_or_changed_word() {
    use Encoding::*;
    for (i, encoding) in [Rgb8, Rgb16, Rgba8, Tint8, Tint16, Tint16].into_iter().enumerate() {
        let data: Vec<_> = (0..PIXELS).map(|j| {
            let t=(j as u16).wrapping_mul(35579);
            let byte=(t&255)*257;
            match i {
                0=>[byte,257,65535,4321],
                1=>[t,33,0,0],
                2=>[byte,257,65535,(t>>8)*257],
                3=>[128,8759,122,byte],
                4=>[128,8759,122,t],
                _=>if j%5==0{[0;4]}else{[128,8759,122,t]},
            }
        }).collect();
        let mut codec=Codec::new();
        let tile=Tile::from_pixels(data).unwrap();
        let key=codec.pixels(&tile).unwrap();
        codec.packed.resize(BYTES,0);
        let (observed,len)=pack(&codec.source,&mut codec.packed,BYTES).unwrap();
        assert_eq!(observed,encoding);
        codec.packed.truncate(len);
        let mut header=Header { key, encoding, encoded: crc32fast::hash(&codec.packed), length:len };
        codec.decode(header).unwrap();
        assert!(codec.same());
        codec.packed[len-1]^=1;
        assert!(codec.decode(header).is_err());
        header.encoded=crc32fast::hash(&codec.packed);
        assert!(codec.decode(header).is_err());
        codec.packed.pop();
        header.encoded=crc32fast::hash(&codec.packed);
        assert!(codec.decode(header).is_err());
    }
}

#[test]
fn mixing_two_forms_of_empty_rgb_is_never_silently_quantized() {
    let mut words=vec![[173,19,37,100];PIXELS];
    words[0]=[0;4];
    words[1]=[173,19,37,0];
    let mut c=Codec::new();
    c.pixels(&Tile::from_pixels(words).unwrap()).unwrap();
    let mut dst=vec![0;BYTES];
    assert!(pack(&c.source,&mut dst,BYTES).is_none());
}
