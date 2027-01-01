//! Decimate on a fixed document-space grid. At coarse zoom a single
//! retained texel can represent a footprint larger than a canvas tile.
//! Visit only tiles containing sample centres, then borrow short rows
//! without expanding compressed pages or looking up a layer per pixel.
use mousedraw_canvas::{
    Color, Coord, Document, EDGE, Layer, Tile, Tiles, blend_at, effect, mul,
    sample, sample_span, tiles, vector_mask,
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
struct Axis {
    first: u32,
    last: u32,
    count: u32,
    step: u32,
}

#[derive(Clone, Copy)]
struct Run {
    start: u32,
    end: u32,
    pixel: u32,
}

impl Axis {
    #[inline]
    fn at(self, index:u32) -> u32 {
        (self.first + self.step * index).min(self.last)
    }

    fn local(self, run: Run, out: &mut [u8; tiles::SIDE]) -> &[u8] {
        let local = &mut out[..(run.end-run.start) as usize];
        for (i, v) in local.iter_mut().enumerate() {
            *v = (self.at(run.start + i as u32) % EDGE) as u8;
        }
        local
    }

    // Each half-open range belongs to a single tile. Include a truncated
    // final cell in its actual edge tile even if its centre is off sheet.
    fn runs(self) -> impl Iterator<Item=Run> {
        let mut start=0;
        std::iter::from_fn(move || {
            if start>=self.count { return None; }
            let pixel=self.at(start);
            let edge=(pixel/EDGE+1)*EDGE;
            let end=if edge>self.last {self.count}
                else {self.count.min(start+(edge-pixel).div_ceil(self.step))};
            let run=Run{start,end,pixel};
            start=end;
            Some(run)
        })
    }
}

#[derive(Clone,Copy)]
pub(super) struct Samples {
    x:Axis,
    y:Axis,
}

#[derive(Clone,Copy)]
struct Block {
    key:Coord,
    x:Run,
    y:Run,
}

impl Samples {
    pub(super) fn new(origin:Coord,size:Coord,step:u32,doc:&Document)->Self {
        let axis=|i:usize,last:u32|Axis{
            first:origin[i]+step/2, last:last-1, count:size[i], step
        };
        Self{x:axis(0,doc.width),y:axis(1,doc.height)}
    }

    fn len(self) -> usize { (self.x.count*self.y.count) as usize }

    #[inline]
    fn blocks(self,plane:&Tiles,mut visit:impl FnMut(Block,&Tile)) {
        if plane.is_empty(){return;}
        for y in self.y.runs(){
            for x in self.x.runs(){
                let key=tiles::coord(x.pixel,y.pixel);
                if let Some(page)=plane.tile(key) {
                    visit(Block{key,x,y},page);
                }
            }
        }
    }

    pub(super) fn plane(self,plane:&Tiles)->Vec<Color> {
        if self.x.step>=EDGE {
            // At this reduction a complete cell spans at least one page.
            // An isolated image has no inter-layer work to amortize here;
            // go straight to each sample without constructing tile runs.
            let mut pixels=Vec::with_capacity(self.len());
            for i in 0..self.y.count {
                let y=self.y.at(i);
                for j in 0..self.x.count {
                    pixels.push(plane.pixel(self.x.at(j),y));
                }
            }
            return pixels;
        }
        let mut pixels=vec![[0;4];self.len()];
        let mut columns = [0; tiles::SIDE];
        let mut rows = [0; tiles::SIDE];
        self.blocks(plane, |block, page| {
            let xs = self.x.local(block.x, &mut columns);
            let ys = self.y.local(block.y, &mut rows);
            let start = (block.y.start * self.x.count + block.x.start) as usize;
            page.copy_grid(xs, ys, self.x.count as usize, &mut pixels[start..]);
        });
        pixels
    }

    /// Match the canvas' multiplication order (opacity, raster mask, vector
    /// mask, clip). A clipped layer borrows the source coverage of its base,
    /// *not* the blended destination alpha or the previous clipped layer.
    /// Plain layers specialize away all coverage reads and writes.
    fn compose<const TRACK:bool>(
        self,doc:&Document,layer:&Layer,target:&mut[Color],base:&mut[u16],
    ) {
        let gain=mul(layer.opacity,layer.fill_opacity);
        if !layer.visible || gain==0 {return;}
        let mask=layer.mask.as_ref().filter(|_|layer.mask_enabled && layer.mask_density!=0);
        let vector=vector_mask::for_layer(doc,layer);
        // Reuse 12 KiB across all source, raster and vector pages. Even
        // a clipped final cell is included at its real document position.
        const BATCH: usize = 512;
        let mut source = [[0; 4]; BATCH];
        let mut matte = [[0; 4]; BATCH];
        let mut cover = [[0; 4]; BATCH];
        let mut columns = [0; tiles::SIDE];
        let mut rows = [0; tiles::SIDE];
        self.blocks(&layer.pixels,|block,page|{
            let raster=mask.and_then(|m|m.tile(block.key));
            let shape=vector.and_then(|(v,_)|v.tile(block.key));
            let gain=if mask.is_some() && raster.is_none(){
                mul(gain,layer.mask_strength(layer.mask_default))
            }else{gain};
            let fade=if shape.is_none(){vector.map_or(65535,|(_,a)|a)}else{65535};
            if gain==0 || fade==0 {return;}
            let xs = self.x.local(block.x, &mut columns);
            let ys = self.y.local(block.y, &mut rows);
            let width = xs.len();
            let mut row = block.y.start;
            for group in ys.chunks(BATCH / width) {
                page.copy_grid(xs, group, width, &mut source);
                if let Some(m) = raster { m.copy_grid(xs, group, width, &mut matte); }
                if let Some(m) = shape { m.copy_grid(xs, group, width, &mut cover); }
                for (j, &local) in group.iter().enumerate() {
                    let y = block.key[1] * EDGE + u32::from(local);
                    let offset = (row * self.x.count + block.x.start) as usize;
                    row += 1;
                    for (i,dst) in target[offset..offset+width].iter_mut().enumerate() {
                        let at = j*width+i;
                        let src = source[at];
                        if src[3]==0 {continue;}
                        let gain = if raster.is_some() { mul(gain,layer.mask_strength(matte[at][3])) } else { gain };
                        let a = if shape.is_some() { cover[at][3] } else { fade };
                        let mut gain=if a==65535 {gain}else{mul(gain,a)};
                        if TRACK {
                            if layer.clip {
                                gain=mul(gain,base[offset+i]);
                                if gain==0 {continue;}
                            } else {
                                base[offset+i]=mul(src[3],gain);
                            }
                        }
                        let x = block.key[0] * EDGE + u32::from(xs[i]);
                        *dst=blend_at(*dst,src,gain,layer.blend,x,y);
                    }
                }
            }
        });
    }

    // The render entry point excludes expensive effects and feathered
    // masks. Preserve the general compositor for adjustments and groups;
    // consecutive 1:1 reads already use its native span kernels.
    pub(super) fn lower(self,doc:&Document,index:usize)->Vec<Color> {
        let layers=&doc.layers[..index];
        if self.x.step==1 || layers.iter().any(|l|l.group || l.parent.is_some()
            || l.visible && effect::adjustment(l)) {
            return self.reference(doc);
        }
        let mut pixels=vec![[0;4];self.len()];
        let mut base=Vec::new();
        for (i,layer) in layers.iter().enumerate() {
            if layer.clip {
                // Clipping below the first base has zero coverage.
                if base.is_empty() {continue;}
            } else if layers.get(i+1).is_some_and(|l|l.clip) {
                // Reset *before* skipping hidden layers or missing pages.
                // An earlier stack must never supply their coverage.
                if base.is_empty() {base.resize(self.len(),0);} else {base.fill(0);}
            } else {
                self.compose::<false>(doc,layer,&mut pixels,&mut []);
                continue;
            }
            self.compose::<true>(doc,layer,&mut pixels,&mut base);
        }
        pixels
    }

    fn reference(self,doc:&Document)->Vec<Color> {
        let lower=doc.below(doc.active);
        let mut pixels=Vec::with_capacity(self.len());
        for i in 0..self.y.count {
            let y=self.y.at(i);
            if self.x.step==1 {
                let start=pixels.len();
                pixels.resize(start+self.x.count as usize,[0;4]);
                sample_span(&lower,self.x.first,y,false,&mut pixels[start..]);
            } else {
                for j in 0..self.x.count {
                    pixels.push(sample(&lower,self.x.at(j),y,false));
                }
            }
        }
        pixels
    }
}
