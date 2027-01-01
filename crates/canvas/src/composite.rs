//! A view of one region of a single tile. The picker and flattener traverse
//! the same blend stack with the same absolute coordinates and mask defaults.
mod rows;
mod backdrop;
pub use backdrop::DisplayBackdrop;
pub use rows::CompositeRows;
use crate::Layer;
use crate::{
    Blend, CLEAR, Color, Coord, Document, EDGE, LayerId, PIXELS, blend, blend_at, interpolate, mul,
    tiles,
};
// A pass-through group beneath a clipping stack needs its alpha on a
// transparent backdrop. Nested groups share one coverage memo per region,
// so a chain of clipped folders cannot grow exponentially.
type Coverage = std::collections::BTreeMap<LayerId, Box<[u16]>>;
struct Region<'a> {
    doc: &'a Document,
    key: Coord,
    start: usize,
}
impl Region<'_> {
    fn render(&self, out: &mut [Color], parent: Option<LayerId>, depth: u16, cache: &mut Coverage) {
        #[cfg(test)]
        if out.len() == PIXELS { clip_replay::record(parent); }
        self.stack(out, parent, depth, cache, self.doc.layers.iter());
    }

    fn stack<'b>(
        &self,
        out: &mut [Color],
        parent: Option<LayerId>,
        depth: u16,
        cache: &mut Coverage,
        layers: impl DoubleEndedIterator<Item = &'b Layer> + ExactSizeIterator + Clone,
    ) {
        if depth > 64 {
            return;
        }
        let mut first = 0;
        let mut initial_alpha = 0;
        // A completely opaque normal source replaces even a pass-through
        // backdrop. Copy its rows directly into the destination and retain
        // the clipping alpha. Point samples keep the forward traversal.
        if (out.len() == PIXELS || layers.len() > 3 && out.len() >= 16)
            && let Some((index, tile)) = layers.clone().enumerate().rev().find_map(|(i, l)| {
                if l.parent != parent || !l.visible || l.clip || l.group
                    || l.blend != Blend::Normal
                    || l.opacity != u16::MAX || l.fill_opacity != u16::MAX
                    || l.mask.is_some() && l.mask_enabled && l.mask_density != 0
                {
                    return None;
                }
                let tile = l.pixels.tile(self.key)?;
                (tile.is_opaque() && crate::vector_mask::for_layer(self.doc, l).is_none()
                    && crate::effect::compiled(l).is_none()).then_some((i, tile))
            })
        {
            if out.len() == PIXELS {
                tile.copy_pixels(out);
            } else {
                let mut row = [CLEAR; tiles::SIDE];
                out.copy_from_slice(tile.scan(self.start, &mut row[..out.len()]));
            }
            initial_alpha = u16::MAX;
            first = index + 1;
        }
        let layers = layers.skip(first);
        let mut base = if layers.clone().any(|l| l.parent == parent && l.clip) {
            vec![initial_alpha; out.len()]
        } else {
            vec![]
        };
        // Reuse one decoded source and two independent alpha strips for
        // this sibling stack. No page stays expanded after composition.
        let mut decoded = Vec::new();
        let mut strip = [CLEAR; tiles::SIDE];
        let mut matte_scratch = Vec::new();
        let mut vector_scratch = Vec::new();
        let width = out.len();
        #[cfg(test)]
        let width = if pressure::individual_reads() { 0 } else { width };
        let mut siblings = layers.filter(|l| l.parent == parent).peekable();
        while let Some(l) = siblings.next() {
            let alpha = mul(l.opacity, l.fill_opacity);
            if alpha == 0 || !l.visible {
                if !l.clip {
                    base.fill(0);
                }
                continue;
            }
            let vector=crate::vector_mask::for_layer(self.doc,l);
            let vector_tile=vector.and_then(|(v,_)|v.tile(self.key));
            let vector_alpha = vector_tile.map(|m| m.alpha_reader(self.start, width, &mut vector_scratch));
            let weight=|alpha:u16,i:usize| match vector {
                None=>alpha,
                Some((_,base))=>mul(alpha,vector_alpha.as_ref().map_or(base,|read|read(i))),
            };
            // Adjustment layers take their input from the composited siblings
            // below them. They never add alpha to a transparent background.
            if !l.group && let Some(program)=crate::effect::compiled(l){
                let mask=l.mask.as_ref().filter(|_|l.mask_enabled&&l.mask_density!=0);
                let page=mask.and_then(|_|l.mask_tile(self.doc.dimensions(),self.key));
                let matte = page.as_deref().map(|m| m.alpha_reader(self.start, width, &mut matte_scratch));
                for (i,dst) in out.iter_mut().enumerate(){
                    let index=self.start+i;
                    let mut factor=if mask.is_some(){
                        mul(alpha,l.mask_strength(matte.as_ref().map_or(l.mask_default, |read| read(i))))
                    }else{alpha};
                    factor=weight(factor,i);
                    if l.clip{factor=mul(factor,base[i]);}
                    else if !base.is_empty(){base[i]=mul(dst[3],factor);}
                    if factor!=0&&dst[3]!=0{
                        let x=self.key[0]*EDGE+index as u32%EDGE;
                        let y=self.key[1]*EDGE+index as u32/EDGE;
                        *dst=crate::effect::adjust_pixel(&program,*dst,factor,l.blend,x,y);
                    }
                }
                continue;
            }
            let pass = l.group && l.passthrough && l.blend == Blend::Normal;
            let local;
            let mut isolated_alpha = None;
            let source = if l.group {
                // Only a following clipped sibling can consume this group's
                // isolated alpha. Even a hidden or empty non-clipped sibling
                // replaces the base, so never look past it.
                #[cfg(test)]
                let legacy = clip_replay::legacy();
                #[cfg(not(test))]
                let legacy = false;
                let replay = pass && !l.clip && !base.is_empty()
                    && (legacy || siblings.peek().is_some_and(|next| next.clip));
                if pass && !l.clip && !replay && alpha == u16::MAX
                    && l.mask.is_none() && vector.is_none()
                {
                    self.render(out, Some(l.id), depth + 1, cache);
                    continue;
                }
                let mut buf = if pass {
                    out.to_vec()
                } else {
                    vec![CLEAR; out.len()]
                };
                self.render(&mut buf, Some(l.id), depth + 1, cache);
                if replay {
                    if !cache.contains_key(&l.id) {
                        let mut coverage = vec![CLEAR; out.len()];
                        self.render(&mut coverage, Some(l.id), depth + 1, cache);
                        let matte = coverage.into_iter().map(|p| p[3]).collect();
                        cache.insert(l.id, matte);
                    }
                    isolated_alpha = cache.get(&l.id);
                }
                local = buf;
                local.as_slice()
            } else if let Some(tile) = l.pixels.tile(self.key) {
                // Revealing a compressed layer should not retain a second
                // 128 KiB copy of every tile after the projection is gone.
                if out.len() == PIXELS {
                    if let Some(data) = tile.contiguous_pixels() {
                        data
                    } else {
                        decoded.resize(PIXELS, CLEAR);
                        tile.copy_pixels(&mut decoded);
                        &decoded
                    }
                } else {
                    tile.scan(self.start, &mut strip[..out.len()])
                }
            } else {
                if !l.clip {
                    base.fill(0);
                }
                continue;
            };
            let mask = if l.mask_enabled && l.mask_density > 0 {
                l.mask.as_ref()
            } else {
                None
            };
            let page = mask.and_then(|_| l.mask_tile(self.doc.dimensions(),self.key));
            let matte = page.as_deref().map(|m| m.alpha_reader(self.start, width, &mut matte_scratch));
            let constant = if mask.is_some() && matte.is_none() {
                mul(alpha, l.mask_strength(l.mask_default))
            } else {
                alpha
            };
            if constant == 0 {
                if !l.clip {
                    base.fill(0);
                }
                continue;
            }
            // A single interval proof covers every pixel in this span.
            // Varying masks, clipping and group pass-through require their
            // normal coverage updates, even on opaque pages.
            if out.len()>=16 && !pass && l.blend==Blend::Normal && constant==65535
                && matte.is_none() && vector.is_none() && base.is_empty(){
                if out.iter().all(|d|d[3]==65535){
                    crate::kernels::Engine::native().over(out,source);
                    continue;
                }
                if out.iter().all(|d|d[3]==0){
                    // A transparent source leaves the existing color word
                    // untouched, including hidden RGB on either layer.
                    for (d,s)in out.iter_mut().zip(source){if s[3]!=0{*d=*s;}}
                    continue;
                }
            }
            let use_runs = !pass && out.len() >= 32;
            #[cfg(test)]
            let use_runs = use_runs && !pressure::legacy();
            if use_runs && matches!(l.blend, Blend::Normal | Blend::Multiply) {
                use mousedraw_ink::blend::blend_span;
                if matte.is_none() && vector.is_none() && base.is_empty() {
                    if blend_span::<true>(out, source, l.blend, |_, _| constant) { continue; }
                } else if blend_span::<false>(out, source, l.blend, |i, src_alpha| {
                    let factor = matte.as_ref().map_or(constant, |read| {
                        mul(alpha, l.mask_strength(read(i)))
                    });
                    let factor = weight(factor, i);
                    if l.clip { return mul(factor, base[i]); }
                    if !base.is_empty() { base[i] = mul(src_alpha, factor); }
                    factor
                }) {
                    continue;
                }
            }
            for (i, (dst, &src)) in out.iter_mut().zip(source).enumerate() {
                let index = self.start + i;
                let mut factor = if let Some(read) = &matte {
                    mul(alpha, l.mask_strength(read(i)))
                } else {
                    constant
                };
                factor=weight(factor,i);
                if l.clip {
                    factor = mul(factor, base[i]);
                } else if !base.is_empty() {
                    base[i] = mul(isolated_alpha.as_ref().map_or(src[3], |p| p[i]), factor);
                }
                if factor == 0 {
                    continue;
                }
                if pass {
                    *dst = interpolate(*dst, src, factor);
                    continue;
                }
                if src[3] == 0 {
                    continue;
                }
                let x = self.key[0] * EDGE + index as u32 % EDGE;
                let y = self.key[1] * EDGE + index as u32 / EDGE;
                *dst = blend_at(*dst, src, factor, l.blend, x, y);
            }
        }
    }
    fn visit(&self, out: &mut [Color], with_paper: bool) {
        if crate::style::present(self.doc){
            crate::style::render(self.doc,self.key,self.start,out);
        }else{
            self.render(out, None, 0, &mut Coverage::new());
        }
        self.paper(out, with_paper);
    }
    fn paper(&self, out: &mut [Color], with_paper: bool) {
        if with_paper && let Some(paper) = self.doc.paper {
            if paper[3]==u16::MAX && out.len()>=8 {
                crate::kernels::Engine::native().paper(out,[paper[0],paper[1],paper[2]]);
            } else {
                for dst in out {
                    *dst = blend(paper, *dst, 65535, Blend::Normal);
                }
            }
        }
    }
}
pub fn sample(doc: &Document, x: u32, y: u32, with_paper: bool) -> Color {
    if x >= doc.width || y >= doc.height {
        return CLEAR;
    }
    let mut out = [CLEAR];
    Region {
        doc,
        key: tiles::coord(x, y),
        start: tiles::offset(x, y),
    }
    .visit(&mut out, with_paper);
    out[0]
}
/// Composite just the requested row. Out-of-bounds pixels stay transparent.
pub fn sample_span(doc: &Document, x: u32, y: u32, with_paper: bool, out: &mut [Color]) {
    spans(doc, x, y, out, |region, line| region.visit(line, with_paper));
}
fn spans(doc: &Document, mut x: u32, y: u32, mut out: &mut [Color],
         mut visit: impl FnMut(Region<'_>, &mut [Color])) {
    out.fill(CLEAR);
    if y >= doc.height {
        return;
    }
    while x < doc.width && !out.is_empty() {
        let n = out.len().min((doc.width - x).min(EDGE - x % EDGE) as usize);
        let (here, tail) = out.split_at_mut(n);
        visit(Region {
            doc,
            key: tiles::coord(x, y),
            start: tiles::offset(x, y),
        }, here);
        x += n as u32;
        out = tail;
    }
}
pub fn flatten_tile(doc: &Document, key: Coord, with_paper: bool) -> Vec<Color> {
    let mut out = vec![CLEAR; PIXELS];
    let [w, h] = doc.tile_size(key);
    if w == 0 || h == 0 {
        return out;
    }
    Region { doc, key, start: 0 }.visit(&mut out, with_paper);
    if h < EDGE {
        out[h as usize * tiles::SIDE..].fill(CLEAR);
    }
    if w < EDGE {
        for row in out.chunks_exact_mut(tiles::SIDE).take(h as usize) {
            row[w as usize..].fill(CLEAR);
        }
    }
    out
}

#[cfg(test)]
mod pressure;

#[cfg(test)]
mod clip_replay;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth, Tiles};

    #[test]
    #[ignore = "release CPU composition of one full tile"]
    fn synthetic_layered_tile() {
        use crate::Tile;
        use std::{sync::Arc, time::Instant};

        let mut d = Document::new(8192, 8192, Depth::Sixteen).unwrap();
        let key = [47, 22];
        for id in 1..=64 {
            if id != 1 { d.layers.push(Layer::empty(id, "色块")); }
            let data = (0..PIXELS).map(|i| {
                let v = (i as u16).wrapping_mul(3191).wrapping_add(id as u16 * 137);
                [v, v.rotate_left(5), v.rotate_left(9), if id == 61 { 65535 } else { v }]
            }).collect();
            let layer = d.layers.last_mut().unwrap();
            layer.pixels.set(key, Some(Arc::new(Tile::from_pixels(data).unwrap())));
            layer.clip = id == 62;
        }
        let expected = flatten_tile(&d, key, false);
        for i in (0..PIXELS).step_by(127) {
            let x = key[0] * EDGE + i as u32 % EDGE;
            let y = key[1] * EDGE + i as u32 / EDGE;
            assert_eq!(expected[i], sample(&d, x, y, false));
        }
        let mut times = Vec::new();
        for cycle in 0..23 {
            let start = Instant::now();
            let tile = flatten_tile(&d, key, false);
            let elapsed = start.elapsed().as_nanos();
            assert_eq!(tile, expected);
            if cycle >= 2 { times.push(elapsed); }
        }
        times.sort_unstable();
        println!("measurement layered_tile depth=16 layers=64 visible=4 p50_ns={} p95_ns={}", times[10], times[19]);
    }

    #[test]
    fn normal_coverage_culls_only_completely_hidden_siblings() {
        let mut d = Document::new(EDGE, EDGE, Depth::Sixteen).unwrap();
        for id in 2..=7 {
            let mut l = Layer::empty(id, "色块");
            let pixel = [id as u16 * 1703, id as u16 * 9127, 42, 65535];
            l.pixels.set([0, 0], Some(std::sync::Arc::new(crate::Tile::from_pixels(vec![pixel; PIXELS]).unwrap())));
            d.layers.push(l);
        }
        d.layers[6].clip = true;
        d.layers[6].opacity = 13000;
        let check = |doc: &Document| {
            let all = flatten_tile(doc, [0,0], true);
            let mut row = vec![CLEAR; tiles::SIDE];
            sample_span(doc, 0, 15, true, &mut row);
            for x in 0..EDGE {
                let p = sample(doc, x, 15, true);
                assert_eq!(row[x as usize], p);
                assert_eq!(all[tiles::offset(x,15)], p);
            }
        };
        check(&d);
        d.layers[5].pixels.row_mut(72, 15, EDGE)[0][3] = 0;
        check(&d);
        d.layers[4].mask = Some(Tiles::default());
        d.layers[4].mask_default = 32768;
        d.layers[3].blend = Blend::Multiply;
        d.layers[2].fill_opacity = 65534;
        check(&d);
        let mut group = Layer::empty(8, "组");
        group.group = true;
        group.passthrough = true;
        for l in &mut d.layers[2..] { l.parent = Some(8); }
        d.layers.push(group);
        check(&d);
    }
    #[test]
    fn normal_stack_span_matches_individual_samples_including_transparent_words(){
        for depth in [Depth::Eight,Depth::Sixteen]{
            let mut d=Document::new(295,3,depth).unwrap();
            let mut paint=Layer::empty(2,"着色");
            let mut hidden=Layer::empty(3,"隐藏色");
            for x in 0..d.width{
                for y in 0..d.height{
                    let pixel=|p:Color|if depth==Depth::Eight{p.map(|c|(c/257)*257)}else{p};
                    let coverage=if y==1&&x==90{65534}else if y==2{0}else{65535};
                    d.active_mut().pixels.row_mut(x,y,295)[0]=pixel([(x*125)as u16,51001,(x*1717)as u16,coverage]);
                    paint.pixels.row_mut(x,y,295)[0]=pixel([1,23777,999,(x*1639)as u16]);
                    hidden.pixels.row_mut(x,y,295)[0]=[65535,51515,3,0];
                }
            }
            d.layers.extend([paint,hidden]);
            for opacity in [65535,65534,40002]{
                d.layers[1].opacity=opacity;
                for y in 0..3{
                    let mut row=vec![CLEAR;292];
                    sample_span(&d,3,y,false,&mut row);
                    for (i,&p) in row.iter().enumerate(){
                        assert_eq!(p,sample(&d,i as u32+3,y,false),"{depth:?} x={} y={y} opacity={opacity}",3+i);
                    }
                }
            }
        }
    }
    #[test]
    fn optimized_paper_is_identical_to_the_picker_across_tiles_and_depths(){
        for depth in [Depth::Eight,Depth::Sixteen]{
            let mut d=Document::new(221,3,depth).unwrap();
            for x in 0..221u32{
                let mut p=[(x*211)as u16,(x*303)as u16,(x*12347)as u16,(x*779)as u16];
                if depth==Depth::Eight{p=p.map(|v|(v/257)*257);}
                d.active_mut().pixels.row_mut(x,1,221)[0]=p;
            }
            for a in [0,32768,65534,65535]{
                d.paper=Some([123,37717,45510,a]);
                let mut row=vec![CLEAR;224];
                sample_span(&d,3,1,true,&mut row);
                let tiles=[flatten_tile(&d,[0,0],true),flatten_tile(&d,[1,0],true)];
                for (i,&p) in row.iter().enumerate(){
                    let x=i as u32+3;
                    let single=sample(&d,x,1,true);
                    assert_eq!(p,single,"{depth:?} {a} x={x}");
                    assert_eq!(tiles[(x/EDGE)as usize][tiles::offset(x,1)],single);
                }
            }
        }
    }
    #[test]
    fn live_adjustment_samples_mask_and_clipping_stack_without_filling_paper(){
        let mut d=Document::new(130,5,Depth::Sixteen).unwrap();
        let raw=[221,32777,4991,33331];
        for x in 127..129{d.active_mut().pixels.row_mut(x,3,130)[0]=raw;}
        let mut l=Layer::empty(2,"反相");
        crate::effect::set_adjustment(&mut l,&mousedraw_tone::Adjustment::new(83,[0;3],[255;3]).unwrap()).unwrap();
        l.mask_default=u16::MAX;
        l.mask=Some(Tiles::default());
        l.mask.as_mut().unwrap().row_mut_with(128,3,130,[0,0,0,u16::MAX])[0]=[0;4];
        d.layers.push(l);
        let inverted=[!raw[0],!raw[1],!raw[2],raw[3]];
        assert_eq!(sample(&d,127,3,false),inverted);
        assert_eq!(sample(&d,128,3,false),raw);
        assert_eq!(sample(&d,126,3,false),CLEAR);
        assert_eq!(sample(&d,126,3,true),[65535;4]);
        let mut row=[CLEAR;3];
        sample_span(&d,126,3,false,&mut row);
        assert_eq!(row,[CLEAR,inverted,raw]);
        d.layers[1].clip=true;
        d.layers[1].opacity=12345;
        assert_eq!(sample(&d,127,3,false),interpolate(raw,inverted,mul(raw[3],12345)));
        d.layers[0].pixels.row_mut(127,3,130)[0]=[1,2,3,0];
        assert_eq!(sample(&d,127,3,false),CLEAR);
        assert_eq!(flatten_tile(&d,[1,0],false)[3*128],raw);
    }
    #[test]
    fn unsupported_adjustment_uses_preserved_raster(){
        let mut d=Document::new(11,5,Depth::Sixteen).unwrap();
        let value=[449,23233,8,42255];
        d.active_mut().pixels.row_mut(3,2,11)[0]=value;
        d.active_mut().metadata.insert(crate::effect::ADJUSTMENT.into(),"{\"command\":9999}".into());
        assert_eq!(sample(&d,3,2,false),value);
    }
    #[test]
    fn clipping_through_a_deep_folder_stack_uses_each_coverage_once() {
        let mut doc = Document::new(1, 1, Depth::Sixteen).unwrap();
        doc.active_mut().pixels.row_mut(0, 0, 1)[0] = [998, 2448, 7704, 32768];
        let mut base = 1;
        for i in 0..32 {
            let mut group = Layer::empty(i * 2 + 2, String::new());
            group.group = true;
            group.passthrough = true;
            let mut clipped = Layer::empty(i * 2 + 3, String::new());
            clipped.clip = true;
            doc.layer_mut(base).unwrap().parent = Some(group.id);
            if base != 1 {
                doc.layer_mut(base + 1).unwrap().parent = Some(group.id);
            }
            base = group.id;
            doc.layers.extend([group, clipped]);
        }
        doc.validate().unwrap();
        let mut cache = Coverage::new();
        let mut value = [CLEAR];
        Region {
            doc: &doc,
            key: [0, 0],
            start: 0,
        }
        .render(&mut value, None, 0, &mut cache);
        assert_eq!(value[0], [998, 2448, 7704, 32768]);
        assert_eq!(cache.len(), 32);
    }
    #[test]
    fn blend_endpoints_and_precision() {
        assert_eq!(
            blend(CLEAR, [12345, 222, 1, 654], 65535, Blend::Screen),
            [12345, 222, 1, 654]
        );
        assert_eq!(
            blend(
                [10, 20, 30, 65535],
                [30, 40, 50, 32768],
                65535,
                Blend::Normal
            ),
            [20, 30, 40, 65535]
        );
        assert_eq!(
            blend([65535; 4], [1234, 55000, 23, 65535], 65535, Blend::Multiply),
            [1234, 55000, 23, 65535]
        );
    }
    #[test]
    fn masked_composite_matches_sample() {
        let mut d = Document::new(300, 130, Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(128, 128, 300)[0] = [1, 26000, 1567, 34000];
        let mut top = Layer::empty(2, "top");
        top.clip = true;
        top.pixels.row_mut(128, 128, 300)[0] = [30000, 45000, 300, 60000];
        let mut mask = Tiles::default();
        mask.row_mut(128, 128, 300)[0] = [0, 0, 0, 22222];
        top.mask = Some(mask);
        d.layers.push(top);
        for mode in Blend::ALL {
            d.layers[1].blend = *mode;
            for paper in [false, true] {
                let pixels = flatten_tile(&d, [1, 1], paper);
                assert_eq!(pixels[0], sample(&d, 128, 128, paper));
                assert_eq!(pixels[1], sample(&d, 129, 128, paper));
            }
        }
    }
}

#[cfg(test)]
mod stack_tests {
    use super::*;
    use crate::{Depth, Editor, Selection};
    #[test]
    fn pass_group_inherits_backdrop_then_fades_finished_result() {
        let mut doc = Document::new(2, 2, Depth::Sixteen).unwrap();
        let paper = [42000, 31000, 1134, 65535];
        let ink = [42000, 2800, 1288, 65535];
        doc.active_mut().pixels.row_mut(0, 0, 2)[0] = paper;
        let mut layer = Layer::empty(2, "mix");
        layer.pixels.row_mut(0, 0, 2)[0] = ink;
        layer.blend = Blend::Multiply;
        doc.layers.push(layer);
        doc.active = 2;
        let normal = sample(&doc, 0, 0, false);
        let mut e = Editor::new(doc);
        e.group_layers(&[2]).unwrap();
        assert_eq!(normal, sample(e.doc(), 0, 0, false));
        e.edit("fade", |d| {
            d.active_mut().opacity = 1234;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            sample(e.doc(), 0, 0, false),
            interpolate(paper, normal, 1234)
        );
        e.edit("isolate", |d| {
            d.active_mut().passthrough = false;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            sample(e.doc(), 0, 0, false),
            blend(paper, ink, 1234, Blend::Normal)
        );
        assert!(e.reparent(3, Some(3)).is_err());
        e.ungroup().unwrap();
        assert_eq!(e.doc().layers.len(), 2);
    }
    #[test]
    fn mask_defaults_are_virtual_and_density_interpolates_with_white() {
        let mut d = Document::new(256, 128, Depth::Sixteen).unwrap();
        for x in [0, 128] {
            d.active_mut().pixels.row_mut(x, 0, 256)[0] = [65000; 4];
        }
        let mut a = Selection::new(d.dimensions(), 65535);
        a.row_mut(0, 0)[0] = 0;
        a.install_mask(d.active_mut());
        assert_eq!(sample(&d, 0, 0, false), CLEAR);
        assert_eq!(sample(&d, 128, 0, false), [65000; 4]);
        d.active_mut().mask_density = 32767;
        assert_eq!(sample(&d, 0, 0, false)[3], 32500);
        assert_eq!(flatten_tile(&d, [1, 0], false)[0], [65000; 4]);
    }
}
