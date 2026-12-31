//! Immutable tip and grain textures. The pen owns the coverage decoding
//! and optional reduction levels. The preview never calls Texture::prepare.
use mousedraw_ink::Texture;
use std::collections::HashMap;
use std::sync::Weak;
use wgpu::{BindGroup, BindGroupLayout, Device, Queue, TextureFormat, TextureView};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    alpha: usize,
    owner: usize,
    width: u32,
    height: u32,
    stride: u32,
}

const MIB: u32 = 1024 * 1024;
const DEFAULT_CACHE: usize = 64 * MIB as usize;

// Keep the entire sequence resident even when the sampler visits every tip
// in one frame. A 24-image set must not evict its own first tip on each dab.
// A primary chain reserves 24 MiB, and dual and paper reserve 8 MiB each.
// Power-of-two reductions make precomputed levels directly reusable.
fn minimum_level(width: u32, height: u32, colored: bool, budget: u32) -> u32 {
    let limit = if colored { 1024 } else { 4096 };
    let channels = if colored { 8 } else { 2 };
    let mut level = 0;
    let (mut w, mut h) = (width, height);
    while (w > limit || h > limit || w * h * channels > budget) && (w != 1 || h != 1) {
        w = w.div_ceil(2);
        h = h.div_ceil(2);
        level += 1;
    }
    level
}

#[derive(Clone)]
pub(super) struct Plane {
    source: Texture,
    level: u32,
    key: Key,
}

impl Plane {
    pub fn new(source: &Texture, scale: f32) -> Self {
        Self::bounded(source, scale, 8 * MIB)
    }

    pub fn primary(source: &Texture, scale: f32, tips: usize) -> Self {
        Self::bounded(source, scale, 24 * MIB / (tips.clamp(1, 24) as u32))
    }

    fn bounded(source: &Texture, scale: f32, budget: u32) -> Self {
        let span = source.width().max(source.height());
        let minimum = minimum_level(
            source.width(),
            source.height(),
            source.rgb().is_some(),
            budget,
        );
        let wanted = ((-scale.log2()) as u32).clamp(minimum, span.next_power_of_two().ilog2());
        let (width, height, alpha, _) = source.mip(wanted);
        let level = if width == source.width() && height == source.height() {
            0
        } else {
            wanted
        };
        let key = Key {
            alpha: alpha.as_ptr() as usize,
            owner: source.preview_key(),
            width,
            height,
            stride: 1 << minimum.saturating_sub(level),
        };
        Self {
            source: source.clone(),
            level,
            key,
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
pub(super) struct MaterialId([Option<Key>; 3]);

pub(super) struct Material(pub [Option<Plane>; 3]);

impl Material {
    pub fn id(&self) -> MaterialId {
        MaterialId(
            self.0
                .each_ref()
                .map(|source| source.as_ref().map(|p| p.key)),
        )
    }
}

struct Resident {
    // Keep the key unique without retaining the original CPU image or
    // pyramid behind what may be only a few KiB of GPU texture.
    owner: Weak<dyn Send + Sync>,
    view: TextureView,
    bytes: usize,
    frame: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    frame: u64,
    budget: Option<usize>,
    painting: bool,
    white: Option<TextureView>,
    textures: HashMap<Key, Resident>,
}

fn upload(
    device: &Device,
    queue: &Queue,
    format: TextureFormat,
    w: u32,
    h: u32,
    values: &[u8],
) -> TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Local brush plane"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // write_texture accepts the actual row stride, including odd-width R16 data.
    queue.write_texture(
        texture.as_image_copy(),
        values,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(values.len() as u32 / h),
            rows_per_image: Some(h),
        },
        texture.size(),
    );
    texture.create_view(&Default::default())
}

fn load(device: &Device, queue: &Queue, plane: &Plane, frame: u64) -> Resident {
    let (width, height, alpha, rgb) = plane.source.mip(plane.level);
    // CPU-side interleaving is required only for RGB tips. This cap also
    // bounds one-time packing work if the import worker is still preparing.
    let limit = device.limits().max_texture_dimension_2d;
    let stride = width.max(height).div_ceil(limit).max(plane.key.stride);
    let w = width.div_ceil(stride);
    let h = height.div_ceil(stride);
    let index = |i: u32| {
        let x = ((i % w) * stride + stride / 2).min(width - 1);
        let y = ((i / w) * stride + stride / 2).min(height - 1);
        (y * width + x) as usize
    };
    let (view, bytes) = if let Some(colors) = rgb {
        let texels: Vec<_> = (0..w * h)
            .map(|k| {
                let i = index(k);
                let [r, g, b] = colors[i];
                [alpha[i], r, g, b]
            })
            .collect();
        let bytes = bytemuck::cast_slice(&texels);
        (
            upload(device, queue, TextureFormat::Rgba16Uint, w, h, bytes),
            bytes.len(),
        )
    } else {
        let reduced: Vec<u16>;
        let values = if stride == 1 {
            alpha
        } else {
            reduced = (0..w * h).map(|i| alpha[index(i)]).collect();
            &reduced[..]
        };
        let bytes = bytemuck::cast_slice(values);
        (
            upload(device, queue, TextureFormat::R16Uint, w, h, bytes),
            bytes.len(),
        )
    };
    Resident {
        owner: plane.source.preview_owner(),
        view,
        bytes,
        frame,
    }
}

impl Cache {
    /// Brush tips used in this frame may exceed the idle budget. Reusing
    /// them prevents a full texture upload on every point of the same line.
    pub fn set_budget(&mut self, budget: Option<usize>, painting: bool) {
        let next = budget.map(|n| n.min(DEFAULT_CACHE));
        let finished = self.painting && !painting;
        self.painting = painting;
        if self.budget != next || finished && next.is_some() {
            self.budget = next;
            self.evict(painting);
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    pub fn end_frame(&mut self) {
        self.evict(true);
    }

    fn evict(&mut self, protect_current: bool) {
        let mut total = 0;
        let mut current = 0;
        self.textures.retain(|_, tex| {
            if tex.owner.strong_count() == 0 { return false; }
            total += tex.bytes;
            if protect_current && tex.frame == self.frame {
                current += tex.bytes;
            }
            true
        });
        let budget = self.budget.unwrap_or(DEFAULT_CACHE).max(current).min(DEFAULT_CACHE);
        if total > budget {
            let mut age: Vec<_> = self
                .textures
                .iter()
                .map(|(&key, tex)| (tex.frame, key))
                .collect();
            age.sort_unstable_by_key(|v| v.0);
            for (_, key) in age {
                if total <= budget {
                    break;
                }
                if let Some(old) = self.textures.remove(&key) {
                    total -= old.bytes;
                }
            }
        }
    }

    pub fn bind(
        &mut self,
        device: &Device,
        queue: &Queue,
        layout: &BindGroupLayout,
        m: &Material,
    ) -> BindGroup {
        let white: &TextureView = self.white.get_or_insert_with(|| {
            upload(
                device,
                queue,
                TextureFormat::R16Uint,
                1,
                1,
                bytemuck::bytes_of(&u16::MAX),
            )
        });
        for source in m.0.iter().flatten() {
            self.textures
                .entry(source.key)
                .or_insert_with(|| load(device, queue, source, self.frame))
                .frame = self.frame;
        }
        let entries: [wgpu::BindGroupEntry<'_>; 3] = std::array::from_fn(|i| {
            let view: &TextureView = match &m.0[i] {
                Some(plane) => &self.textures[&plane.key].view,
                None => white,
            };
            wgpu::BindGroupEntry {
                binding: i as u32,
                resource: wgpu::BindingResource::TextureView(view),
            }
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Primary, secondary and grain"),
            layout,
            entries: &entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_sequence_budgets_all_heads_before_gpu_upload() {
        for colored in [true, false] {
            for count in 1..=24 {
                let shift = minimum_level(4096, 4096, colored, 24 * MIB / count);
                let side = 4096_u32 >> shift;
                let bytes = if colored { 8 } else { 2 };
                assert!(count * side * side * bytes <= 24 * MIB);
            }
        }
    }

    #[test]
    fn recycling_pixel_addresses_cannot_reuse_a_dead_gpu_entry() {
        let old = Texture::colored(5, 7, vec![[123; 4]; 35]).unwrap();
        let old_key = Plane::new(&old, 1.).key;
        let witness = old.preview_owner();
        let clone = old.clone();
        assert!(old_key == Plane::new(&clone, 1.).key);
        drop(old);
        assert!(witness.strong_count() > 0);
        drop(clone);
        assert_eq!(witness.strong_count(), 0);
        for value in 0..64u16 {
            let next = Texture::colored(5, 7, vec![[value; 4]; 35]).unwrap();
            let mut key = Plane::new(&next, 1.).key;
            // Force a collision of the original pixel address, even on
            // allocators that do not naturally reuse the previous block.
            key.alpha = old_key.alpha;
            assert!(old_key != key);
        }
        drop(witness);
    }

    #[test]
    fn unprepared_mips_do_not_block_or_alias_prepared_mips() {
        let tex = Texture::new(7, 5, vec![32768; 35]).unwrap();
        let coarse = Plane::new(&tex, 0.25);
        assert_eq!([coarse.key.width, coarse.key.height], [7, 5]);
        assert!(coarse.key == Plane::new(&tex.clone(), 1.).key);
        tex.prepare();
        let ready = Plane::new(&tex, 0.25);
        assert_eq!([ready.key.width, ready.key.height], [2, 2]);
        assert!(coarse.key != ready.key);
        assert_eq!(coarse.level, 0);
    }
}
