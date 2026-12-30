//! A view of one region of a single tile. The picker and flattener traverse
//! the same blend stack with the same absolute coordinates and mask defaults.
#[cfg(test)]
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
        if depth > 64 {
            return;
        }
        let layers = &self.doc.layers;
        let mut base = if layers.iter().any(|l| l.parent == parent && l.clip) {
            vec![0; out.len()]
        } else {
            vec![]
        };
        for l in layers.iter().filter(|l| l.parent == parent) {
            let alpha = mul(l.opacity, l.fill_opacity);
            if alpha == 0 || !l.visible {
                if !l.clip {
                    base.fill(0);
                }
                continue;
            }
            let vector=crate::vector_mask::for_layer(self.doc,l);
            let vector_tile=vector.and_then(|(v,_)|v.tile(self.key));
            let weight=|alpha:u16,index:usize| match vector {
                None=>alpha,
                Some((_,base))=>mul(alpha,vector_tile.map_or(base,|v|v.pixels()[index][3])),
            };
            // Adjustment layers take their input from the composited siblings
            // below them. They never add alpha to a transparent background.
            if !l.group && let Some(program)=crate::effect::compiled(l){
                let mask=l.mask.as_ref().filter(|_|l.mask_enabled&&l.mask_density!=0);
                let page=mask.and_then(|_|l.mask_tile(self.doc.dimensions(),self.key));
                let tile=page.as_deref();
                for (i,dst) in out.iter_mut().enumerate(){
                    let index=self.start+i;
                    let mut factor=if mask.is_some(){
                        mul(alpha,l.mask_strength(tile.map_or(l.mask_default,|m|m.pixels()[index][3])))
                    }else{alpha};
                    factor=weight(factor,index);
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
                if pass && alpha == u16::MAX && l.mask.is_none() && vector.is_none() && base.is_empty() {
                    self.render(out, Some(l.id), depth + 1, cache);
                    continue;
                }
                let mut buf = if pass {
                    out.to_vec()
                } else {
                    vec![CLEAR; out.len()]
                };
                self.render(&mut buf, Some(l.id), depth + 1, cache);
                if pass && !l.clip && !base.is_empty() {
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
                &tile.pixels()[self.start..self.start + out.len()]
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
            let matte = page.as_deref();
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
            for (i, (dst, &src)) in out.iter_mut().zip(source).enumerate() {
                let index = self.start + i;
                let mut factor = if let Some(m) = matte {
                    mul(alpha, l.mask_strength(m.pixels()[index][3]))
                } else {
                    constant
                };
                factor=weight(factor,index);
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
pub fn sample_span(doc: &Document, mut x: u32, y: u32, with_paper: bool, mut out: &mut [Color]) {
    out.fill(CLEAR);
    if y >= doc.height {
        return;
    }
    while x < doc.width && !out.is_empty() {
        let n = out.len().min((doc.width - x).min(EDGE - x % EDGE) as usize);
        let (here, tail) = out.split_at_mut(n);
        Region {
            doc,
            key: tiles::coord(x, y),
            start: tiles::offset(x, y),
        }
        .visit(here, with_paper);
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
mod tests {
    use super::*;
    use crate::{Depth, Tiles};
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
