//! Immutable tip and grain textures. The pen owns the coverage decoding
//! and optional reduction levels. The preview never calls Texture::prepare.
use mousedraw_ink::Texture;
use std::collections::HashMap;
use wgpu::{BindGroup, BindGroupLayout, Device, Queue, TextureFormat, TextureView};

#[derive(Clone,Copy,PartialEq,Eq,Hash)]
struct Key {
    alpha: usize,
    color: usize,
    width: u32,
    height: u32,
}

#[derive(Clone)]
pub(super) struct Plane {
    source: Texture,
    level: u32,
    key: Key,
}

impl Plane {
    pub fn new(source:&Texture, scale:f32) -> Self {
        let span=source.width().max(source.height());
        let wanted=((-scale.log2()) as u32).min(span.next_power_of_two().ilog2());
        let (width,height,alpha,color)=source.mip(wanted);
        let level=if width==source.width() && height==source.height() {0} else {wanted};
        let key=Key {
            alpha:alpha.as_ptr() as usize,
            color:color.map_or(0,|rgb|rgb.as_ptr() as usize),
            width,height,
        };
        Self { source:source.clone(), level, key }
    }
}

#[derive(PartialEq,Eq,Hash)]
pub(super) struct MaterialId([Option<Key>;3]);

pub(super) struct Material(pub [Option<Plane>;3]);

impl Material {
    pub fn id(&self) -> MaterialId {
        MaterialId(self.0.each_ref().map(|source| source.as_ref().map(|p|p.key)))
    }
}

struct Resident {
    // Keeps the identity of a cached Arc alive until its last view is removed.
    _source: Texture,
    view: TextureView,
    bytes: usize,
    frame: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    frame: u64,
    white: Option<TextureView>,
    textures: HashMap<Key,Resident>,
}

fn upload(
    device:&Device,queue:&Queue,format:TextureFormat,w:u32,h:u32,values:&[u8],
) -> TextureView {
    let texture=device.create_texture(&wgpu::TextureDescriptor {
        label:Some("Local brush plane"),
        size:wgpu::Extent3d {width:w,height:h,depth_or_array_layers:1},
        mip_level_count:1,
        sample_count:1,
        dimension:wgpu::TextureDimension::D2,
        format,
        usage:wgpu::TextureUsages::TEXTURE_BINDING|wgpu::TextureUsages::COPY_DST,
        view_formats:&[],
    });
    // write_texture accepts the actual row stride, including odd-width R16 data.
    queue.write_texture(texture.as_image_copy(),values,wgpu::TexelCopyBufferLayout {
        offset:0,bytes_per_row:Some(values.len() as u32/h),rows_per_image:Some(h),
    },texture.size());
    texture.create_view(&Default::default())
}

fn load(device:&Device,queue:&Queue,plane:&Plane,frame:u64) -> Resident {
    let (width,height,alpha,rgb)=plane.source.mip(plane.level);
    // CPU-side interleaving is required only for RGB tips. This cap also
    // bounds one-time packing work if the import worker is still preparing.
    let limit=device.limits().max_texture_dimension_2d.min(if rgb.is_some(){1024}else{4096});
    let stride=width.max(height).div_ceil(limit);
    let w=width.div_ceil(stride);
    let h=height.div_ceil(stride);
    let index=|i:u32| {
        let x=((i%w)*stride+stride/2).min(width-1);
        let y=((i/w)*stride+stride/2).min(height-1);
        (y*width+x) as usize
    };
    let (view,bytes)=if let Some(colors)=rgb {
        let texels:Vec<_>=(0..w*h).map(|k| {
            let i=index(k);
            let [r,g,b]=colors[i];
            [alpha[i],r,g,b]
        }).collect();
        let bytes=bytemuck::cast_slice(&texels);
        (upload(device,queue,TextureFormat::Rgba16Uint,w,h,bytes),bytes.len())
    } else {
        let reduced:Vec<u16>;
        let values=if stride==1 {alpha} else {
            reduced=(0..w*h).map(|i|alpha[index(i)]).collect();
            &reduced[..]
        };
        let bytes=bytemuck::cast_slice(values);
        (upload(device,queue,TextureFormat::R16Uint,w,h,bytes),bytes.len())
    };
    Resident {_source:plane.source.clone(),view,bytes,frame}
}

impl Cache {
    pub fn begin_frame(&mut self) {
        self.frame=self.frame.wrapping_add(1);
    }

    pub fn end_frame(&mut self) {
        let mut total:usize=self.textures.values().map(|v|v.bytes).sum();
        const BUDGET:usize=64*1024*1024;
        if total>BUDGET {
            let mut age:Vec<_>=self.textures.iter().map(|(&key,tex)|(tex.frame,key)).collect();
            age.sort_unstable_by_key(|v|v.0);
            for (_,key) in age {
                if total<=BUDGET {break;}
                if let Some(old)=self.textures.remove(&key) {total-=old.bytes;}
            }
        }
    }

    pub fn bind(&mut self, device:&Device, queue:&Queue, layout:&BindGroupLayout, m:&Material) -> BindGroup {
        let white:&TextureView=self.white.get_or_insert_with(|| {
            upload(device,queue,TextureFormat::R16Uint,1,1,bytemuck::bytes_of(&u16::MAX))
        });
        for source in m.0.iter().flatten() {
            self.textures.entry(source.key)
                .or_insert_with(||load(device,queue,source,self.frame)).frame=self.frame;
        }
        let entries:[wgpu::BindGroupEntry<'_>;3]=std::array::from_fn(|i| {
            let view:&TextureView=match &m.0[i] {
                Some(plane)=>&self.textures[&plane.key].view,
                None=>white,
            };
            wgpu::BindGroupEntry {binding:i as u32,resource:wgpu::BindingResource::TextureView(view)}
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label:Some("Primary, secondary and grain"),
            layout, entries:&entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unprepared_mips_do_not_block_or_alias_prepared_mips() {
        let tex=Texture::new(7,5,vec![32768;35]).unwrap();
        let coarse=Plane::new(&tex,0.25);
        assert_eq!([coarse.key.width,coarse.key.height],[7,5]);
        assert!(coarse.key==Plane::new(&tex.clone(),1.).key);
        tex.prepare();
        let ready=Plane::new(&tex,0.25);
        assert_eq!([ready.key.width,ready.key.height],[2,2]);
        assert!(coarse.key!=ready.key);
        assert_eq!(coarse.level,0);
    }
}
