//! A small, independent PNG. Its bytes are never imported as document pixels.
use crate::{DAMAGED, Result, block::THUMB_LIMIT, tick};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mousedraw_canvas::{Blend, Document, EDGE, flatten_tile, rgba8, sample,style,tiles};
use mousedraw_workset::Context;
use mousedraw_canvas::{effect,vector_mask};
use serde::{Deserialize,de::IgnoredAny};
use crate::directory::Metadata;
use std::collections::BTreeMap;

mod flat;
mod stored;

/// Yield for actual work rather than every (mostly empty) layer of every
/// thumbnail band. A Save checkpoint can wait 1–3 ms while ink or memory
/// is under pressure. Cancellation and shutdown are still observed at
/// every original boundary, even when no CPU slice has been used.
struct CoverSlice<'a> {
    ctx: &'a Context,
    start: std::time::Instant,
}

impl<'a> CoverSlice<'a> {
    fn new(ctx: &'a Context) -> Self {
        Self { ctx, start: std::time::Instant::now() }
    }

    fn poll(&mut self) -> Result<()> {
        if self.ctx.cancelled() || self.start.elapsed() >= std::time::Duration::from_millis(1) {
            self.ctx.checkpoint()?;
            self.start = std::time::Instant::now();
        }
        Ok(())
    }
}

/// Older embedded documents may contain the editable path but no coverage
/// plane. Do not interpret the missing cache as permission to show all paint.
pub(super) fn active_mask(row:&str)->bool{
    if !row.contains("\"vectorMask\"")&&!row.contains("\\u"){return false;}
    #[derive(Deserialize)]
    struct Row{
        #[serde(rename="vectorMask")]
        mask:Option<IgnoredAny>,
        #[serde(rename="vectorMaskEnabled")]
        enabled:Option<bool>,
    }
    serde_json::from_str::<Row>(row).map_or(true,|r|r.mask.is_some()&&r.enabled!=Some(false))
}

pub(super) fn incomplete_mask<T>(id:u64,meta:&Metadata,planes:&BTreeMap<String,T>)->bool{
    let present=!planes.is_empty()&&planes.contains_key(&vector_mask::key(id));
    if let Some(base)=meta.get(vector_mask::BASE){
        return !present||base.parse::<u16>().is_err();
    }
    present||meta.get(effect::OLD_ROW).is_some_and(|s|active_mask(s))
}

fn work(doc: &Document, parent: Option<u64>) -> u64 {
    let clips = doc.layers.iter().any(|l| l.parent == parent && l.clip);
    let mut cost = doc.layers.len() as u64;
    for layer in doc
        .layers
        .iter()
        .filter(|l| l.parent == parent && l.group && l.visible)
    {
        let twice = layer.passthrough && layer.blend == Blend::Normal && !layer.clip && clips;
        let children = work(doc, Some(layer.id));
        cost = cost.saturating_add(children.saturating_mul(if twice { 2 } else { 1 }));
    }
    cost
}

fn source(p:u32,out:u32,side:u32)->u32{(2*p+1)*side/(2*out)}

fn coverage(n:u32,out:u32)->Result<Vec<std::ops::Range<u32>>>{
    let mut runs = Vec::new();
    crate::prepare_buffer(&mut runs, n.div_ceil(EDGE) as usize, 0..0)
        .map_err(|_| crate::write::LOW_MEMORY)?;
    for i in 0..out{
        let coord=source(i,out,n)/EDGE;
        let r=&mut runs[coord as usize];
        if r.start==r.end{r.start=i;}
        r.end=i+1;
    }
    Ok(runs)
}

/// Stream the same straight 16-bit point samples used by the flat cover
/// compositor. False leaves the destination untouched and the caller can
/// use its general row compositor. Never approximate a neighbourhood.
pub fn sample_flat_preview(
    doc: &Document, size: [u32; 2], ctx: &Context, emit: impl FnMut(mousedraw_canvas::Color),
) -> Result<bool> {
    ctx.checkpoint()?;
    if doc.width > mousedraw_canvas::MAX_SIDE || doc.height > mousedraw_canvas::MAX_SIDE
        || size.into_iter().zip(doc.dimensions()).any(|(n, span)| n == 0 || n > 384 || n > span)
        || !flat::supports(doc) || style::present(doc)
        || doc.layers.iter().any(|l| (l.visible && l.opacity != 0 && l.mask_halo() > 0)
            || incomplete_mask(l.id, &l.metadata, &doc.planes))
    {
        return Ok(false);
    }
    // The complete band workspace is allocated before the first pixel.
    // Only a capacity refusal can request the lower-memory row fallback.
    match flat::visit(doc, size, ctx, emit) {
        Err(e) if e == crate::write::LOW_MEMORY => Ok(false),
        result => result.map(|()| true),
    }
}

/// Style kernels operate on neighbourhoods. Group samples by source tile,
/// including those where outlines and shadows extend past the stored paint.
fn styled(doc:&Document,[w,h]:[u32;2],ctx:&Context)->Result<Vec<u8>>{
    let mut out = stored::pixels(w, h)?;
    out.resize((w * h * 4) as usize, 0);
    if let Some(paper)=doc.paper{
        let c=rgba8(paper);
        for dst in out.chunks_exact_mut(4){dst.copy_from_slice(&c);}
    }
    let xs=coverage(doc.width,w)?;
    let ys=coverage(doc.height,h)?;
    let mut slice = CoverSlice::new(ctx);
    let radius=doc.style_reach().0;
    for (cy,yr) in ys.iter().enumerate(){
        if yr.start==yr.end{continue;}
        slice.poll()?;
        let cy=cy as u32;
        for key in doc.content_in([0,cy],[(doc.width-1)/EDGE,cy]){
            let xr=&xs[key[0]as usize];
            if xr.start==xr.end{continue;}
            slice.poll()?;
            let count=xr.len()*yr.len();
            let page=(count>=64||radius>=8&&count>=6).then(||flatten_tile(doc,key,true));
            for y in yr.clone(){
                let sy=source(y,h,doc.height);
                for x in xr.clone(){
                    let sx=source(x,w,doc.width);
                    let p=if let Some(pixels)=&page{pixels[tiles::offset(sx,sy)]}
                        else{sample(doc,sx,sy,true)};
                    let at=(4*(w*y+x))as usize;
                    out[at..at+4].copy_from_slice(&rgba8(p));
                }
            }
        }
    }
    Ok(out)
}

// Both capture paths must use the same admission checks, dimensions and
// neighbourhood policy. Running this again after a failed allocation also
// observes cancellation before the first streamed byte.
fn layout(doc: &Document, ctx: &Context) -> Result<Option<([u32; 2], bool)>> {
    ctx.checkpoint()?;
    let mut slice = CoverSlice::new(ctx);
    let mut neighbourhood=false;
    for layer in &doc.layers{
        slice.poll()?;
        if incomplete_mask(layer.id,&layer.metadata,&doc.planes){return Ok(None);}
        neighbourhood|=layer.visible&&layer.opacity!=0&&layer.mask_halo()!=0;
    }
    // Keep work bounded for deep clipped hierarchies. No cover is safer
    // than a misleading flat preview of an unrendered subtree.
    let samples = 32_000_000 / work(doc, None).max(1);
    if samples < 1024 {
        return Ok(None);
    }
    let limit = (samples as f64).sqrt().min(384.) as u32;
    let span = doc.width.max(doc.height);
    let size = doc
        .dimensions()
        .map(|d| ((d * limit.min(span) + span / 2) / span).max(1));
    Ok(Some((size, neighbourhood || style::present(doc))))
}

pub(crate) fn render(doc: &Document, ctx: &Context) -> Result<Option<Vec<u8>>> {
    let Some((size, neighbourhood)) = layout(doc, ctx)? else { return Ok(None); };
    let [w, h] = size;
    let pixels=if neighbourhood{
        styled(doc,size,ctx)?
    }else if flat::supports(doc){
        flat::render(doc,size,ctx)?
    }else{
        let mut pixels = stored::pixels(w, h)?;
        for y in 0..h {
            tick(ctx, y as usize)?;
            let sy = source(y, h, doc.height);
            for x in 0..w {
                pixels.extend(rgba8(sample(doc, source(x, w, doc.width), sy, true)));
            }
        }
        pixels
    };
    if ctx.cancelled() { ctx.checkpoint()?; }
    // The fast PNG encoder grows a private IDAT vector even if its output
    // is preallocated. Probe for it while holding the output allocation.
    // If either request fails, the pixel buffer already fits a stored PNG.
    let fast = crate::write::scratch(pixels.len() + 32 * 1024)
        .filter(|_| crate::write::scratch(2 * pixels.len() + 128 * 1024).is_some());
    let bytes = if let Some(mut bytes) = fast {
        PngEncoder::new(&mut bytes)
            .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
            .map_err(|_| "工程封面编码失败")?;
        bytes
    } else {
        #[cfg(test)]
        if std::env::var_os("MD_PRESSURE_MODE").is_some() { eprintln!("bounded_cover {w} {h}"); }
        stored::in_place(pixels, w, h)?
    };
    validate(&bytes)?;
    Ok(Some(bytes))
}

/// Only used by the staging writer after render() returned LOW_MEMORY.
/// A group or neighbourhood operation may need more than one source row.
/// Never silently drop it, reduce the cover or skip a requested preview.
pub(super) struct Stream<'a> {
    doc: &'a Document,
    size: [u32; 2],
    pub(super) len: usize,
}

impl<'a> Stream<'a> {
    pub(super) fn plan(doc: &'a Document, ctx: &Context) -> Result<Self> {
        let Some((size, false)) = layout(doc, ctx)? else {
            return Err(crate::write::LOW_MEMORY.into());
        };
        if !flat::supports(doc) { return Err(crate::write::LOW_MEMORY.into()); }
        Ok(Self { doc, size, len: stored::length(size[0], size[1])? })
    }

    pub(super) fn write(self, ctx: &Context, emit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let [w, h] = self.size;
        let mut slice = CoverSlice::new(ctx);
        stored::stream(w, h, |y, row| {
            let sy = source(y, h, self.doc.height);
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                if x.is_multiple_of(32) { slice.poll()?; }
                let sx = source(x as u32, w, self.doc.width);
                pixel.copy_from_slice(&rgba8(sample(self.doc, sx, sy, true)));
            }
            Ok(())
        }, emit)
    }
}

#[cfg(test)]
#[test]
fn saved_cover_includes_a_zero_fill_outline_and_translucent_paper(){
    use mousedraw_canvas::{Depth,effect::OLD_ROW};
    let ctx=Context::standalone();
    let mut doc=Document::new(517,127,Depth::Sixteen).unwrap();
    doc.paper=Some([103,1101,49271,21583]);
    let row=doc.active_mut();
    row.pixels.row_mut(127,64,517)[0]=[65535;4];
    row.fill_opacity=0;
    row.metadata.insert(OLD_ROW.into(),r##"{"style":{"items":[{"id":"s","kind":"stroke","size":7,"side":"outside","color":"#32BD5D"}]}}"##.into());
    assert!(style::present(&doc));
    let raw=render(&doc,&ctx).unwrap().unwrap();
    let image=image::load_from_memory(&raw).unwrap().to_rgba8();
    let (w,h)=image.dimensions();
    let mut outside=false;
    for y in 0..h{
        let sy=source(y,h,doc.height);
        for x in (0..w).step_by(3){
            let sx=source(x,w,doc.width);
            if sx.abs_diff(127)>12&&x%63!=0{continue;}
            let expected=rgba8(sample(&doc,sx,sy,true));
            assert_eq!(image.get_pixel(x,y).0,expected,"at {sx} {sy}");
            outside|=sx>=128&&expected!=rgba8(doc.paper.unwrap());
        }
    }
    assert!(outside);
}

pub(crate) fn validate(bytes: &[u8]) -> Result<()> {
    if bytes.len() < 33
        || bytes.len() > THUMB_LIMIT
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || &bytes[12..16] != b"IHDR"
        || bytes[24..29] != [8, 6, 0, 0, 0]
    {
        return Err(DAMAGED.into());
    }
    for field in [&bytes[16..20], &bytes[20..24]] {
        if !(1..=384).contains(&u32::from_be_bytes(field.try_into().unwrap())) {
            return Err(DAMAGED.into());
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn cancelling_an_empty_band_does_not_wait_for_a_cpu_slice() {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Context::from_stop(stop.clone());
    let mut slice = CoverSlice::new(&ctx);
    slice.poll().unwrap();
    stop.store(true, Ordering::Release);
    assert!(slice.poll().is_err());
    let doc = Document::new(4096, 4096, mousedraw_canvas::Depth::Sixteen).unwrap();
    assert!(render(&doc, &ctx).is_err());
    assert!(flat::render(&doc, [384, 384], &ctx).is_err());
}
