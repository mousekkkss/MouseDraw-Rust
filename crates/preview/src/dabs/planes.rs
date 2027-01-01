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
const RGB_EDGE: usize = 1024;
const ALPHA_EDGE: usize = 4096;
const CONVERSION_BYTES: usize = 512 << 10;

// Keep the entire sequence resident even when the sampler visits every tip
// in one frame. A 24-image set must not evict its own first tip on each dab.
// A primary chain reserves 24 MiB, and dual and paper reserve 8 MiB each.
// Power-of-two reductions make precomputed levels directly reusable.
fn minimum_level(width: u32, height: u32, colored: bool, budget: u32) -> u32 {
    let limit = (if colored { RGB_EDGE } else { ALPHA_EDGE }) as u32;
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

fn texture(device: &Device, format: TextureFormat, w: u32, h: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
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
    })
}

fn write_rows(queue: &Queue, texture: &wgpu::Texture, y: u32, rows: u32, values: &[u8]) {
    let mut dst = texture.as_image_copy();
    dst.origin.y = y;
    // write_texture accepts the actual row stride, including odd-width R16 data.
    queue.write_texture(
        dst,
        values,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(values.len() as u32 / rows),
            rows_per_image: Some(rows),
        },
        wgpu::Extent3d {
            height: rows,
            ..texture.size()
        },
    );
}

// Kept off the normal stack. Both formats have at most 8 KiB per
// output row by minimum_level(), including unprepared source textures.
#[cold]
#[inline(never)]
fn emergency_rows<T: bytemuck::Pod, const EDGE: usize>(
    [w, h]: [u32; 2],
    sample: impl Fn(u32) -> T,
    mut write: impl FnMut(u32, u32, &[u8]),
) {
    let mut scratch = [T::zeroed(); EDGE];
    let rows = EDGE as u32 / w;
    for y in (0..h).step_by(rows as usize) {
        let n = rows.min(h - y);
        let data = &mut scratch[..(w * n) as usize];
        for (i, dst) in data.iter_mut().enumerate() {
            *dst = sample(y * w + i as u32);
        }
        write(y, n, bytemuck::cast_slice(data));
    }
}

// write_texture copies each slice before returning. Reuse only the CPU
// conversion workspace. The GPU texture, sampling and total bytes do not
// depend on the budget. An unconstrained cache normally uses one upload.
fn convert<T: bytemuck::Pod, const EDGE: usize>(
    [w, h]: [u32; 2],
    limited: bool,
    sample: impl Fn(u32) -> T,
    mut request: impl FnMut(usize) -> usize,
    mut write: impl FnMut(u32, u32, &[u8]),
) {
    debug_assert!(w > 0 && w as usize <= EDGE);
    let mut rows = if limited {
        h.min((CONVERSION_BYTES / (w as usize * size_of::<T>())) as u32)
    } else {
        h
    };
    let mut scratch = Vec::<T>::new();
    while scratch
        .try_reserve_exact(request((w * rows) as usize))
        .is_err()
    {
        if (w * rows) as usize <= EDGE {
            return emergency_rows::<T, EDGE>([w, h], sample, write);
        }
        rows = rows.div_ceil(2);
    }
    for y in (0..h).step_by(rows as usize) {
        let n = rows.min(h - y);
        scratch.clear();
        scratch.extend((y * w..(y + n) * w).map(&sample));
        write(y, n, bytemuck::cast_slice(&scratch));
    }
}

fn transfer(
    [width, height]: [u32; 2],
    stride: u32,
    alpha: &[u16],
    rgb: Option<&[[u16; 3]]>,
    limited: bool,
    request: impl FnMut(usize) -> usize,
    mut write: impl FnMut(u32, u32, &[u8]),
) {
    let w = width.div_ceil(stride);
    let h = height.div_ceil(stride);
    let index = |i: u32| {
        if stride == 1 {
            return i as usize;
        }
        let x = ((i % w) * stride + stride / 2).min(width - 1);
        let y = ((i / w) * stride + stride / 2).min(height - 1);
        (y * width + x) as usize
    };
    if let Some(colors) = rgb {
        convert::<[u16; 4], RGB_EDGE>(
            [w, h],
            limited,
            |k| {
                let i = index(k);
                let [r, g, b] = colors[i];
                [alpha[i], r, g, b]
            },
            request,
            write,
        );
    } else if stride == 1 {
        write(0, h, bytemuck::cast_slice(alpha));
    } else {
        convert::<u16, ALPHA_EDGE>([w, h], limited, |i| alpha[index(i)], request, write);
    }
}

fn load(device: &Device, queue: &Queue, plane: &Plane, frame: u64, limited: bool) -> Resident {
    let (width, height, alpha, rgb) = plane.source.mip(plane.level);
    let limit = device.limits().max_texture_dimension_2d;
    let stride = width.max(height).div_ceil(limit).max(plane.key.stride);
    let w = width.div_ceil(stride);
    let h = height.div_ceil(stride);
    let (format, bytes) = if rgb.is_some() {
        (TextureFormat::Rgba16Uint, 8)
    } else {
        (TextureFormat::R16Uint, 2)
    };
    let dst = texture(device, format, w, h);
    transfer(
        [width, height],
        stride,
        alpha,
        rgb,
        limited,
        |n| n,
        |y, rows, data| write_rows(queue, &dst, y, rows, data),
    );
    Resident {
        owner: plane.source.preview_owner(),
        view: dst.create_view(&Default::default()),
        bytes: (w * h) as usize * bytes,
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
            let dst = texture(device, TextureFormat::R16Uint, 1, 1);
            write_rows(queue, &dst, 0, 1, bytemuck::bytes_of(&u16::MAX));
            dst.create_view(&Default::default())
        });
        let limited = self.budget.is_some();
        for source in m.0.iter().flatten() {
            self.textures
                .entry(source.key)
                .or_insert_with(|| load(device, queue, source, self.frame, limited))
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
    fn bounded_conversions_preserve_every_word_even_after_reservation_failure() {
        // Odd dimensions include the clamped samples in the last row/column.
        for (width, height, stride, colored) in [
            (1024u32, 1024u32, 1u32, true),
            (1543, 641, 2, true),
            (2045, 1157, 2, false),
        ] {
            let alpha: Vec<_> = (0..width * height)
                .map(|i| if i % 13 == 0 { 0 } else { (i as u16).wrapping_mul(2579) })
                .collect();
            let rgb = colored.then(|| {
                (0..width * height)
                    .map(|i| {
                        let v = i as u16;
                        [!v, v.rotate_left(7), v.wrapping_mul(3103)]
                    })
                    .collect::<Vec<_>>()
            });
            let w = width.div_ceil(stride);
            let h = height.div_ceil(stride);
            let bpp = if colored { 8 } else { 2 };
            for (limited, allowance) in [
                (false, usize::MAX),
                (true, usize::MAX),
                (true, 64 << 10),
                (true, 0),
                (false, 0),
            ] {
                let (mut requested, mut peak, mut calls, mut next) = (0, 0, 0, 0);
                transfer(
                    [width, height],
                    stride,
                    &alpha,
                    rgb.as_deref(),
                    limited,
                    |n| {
                        requested = requested.max(n * bpp);
                        // Deterministic TryReserveError without exhausting memory.
                        if n * bpp <= allowance { n } else { usize::MAX }
                    },
                    |start, rows, bytes| {
                        assert_eq!(start, next);
                        assert!(rows > 0 && start + rows <= h);
                        assert_eq!(bytes.len(), (w * rows) as usize * bpp);
                        calls += 1;
                        next += rows;
                        peak = peak.max(bytes.len());
                        let words = bytemuck::cast_slice::<u8, u16>(bytes);
                        for (i, pixel) in words.chunks_exact(bpp / 2).enumerate() {
                            let x = i as u32 % w;
                            let y = start + i as u32 / w;
                            let sx = (x * stride + stride / 2).min(width - 1);
                            let sy = (y * stride + stride / 2).min(height - 1);
                            let src = (sy * width + sx) as usize;
                            assert_eq!(pixel[0], alpha[src]);
                            if let Some(colors) = &rgb {
                                // Hidden RGB under zero alpha must survive too.
                                assert_eq!(pixel[1..], colors[src]);
                            }
                        }
                    },
                );
                assert_eq!(next, h);
                let total = (w * h) as usize * bpp;
                if limited {
                    assert!(requested <= CONVERSION_BYTES);
                } else {
                    assert_eq!(requested, total);
                }
                if allowance == 0 {
                    assert!(peak <= 8192);
                } else if allowance != usize::MAX {
                    assert!(peak <= allowance);
                } else if !limited {
                    assert_eq!((calls, peak), (1, total));
                } else if width == 1024 {
                    assert_eq!((calls, peak), (16, 512 << 10));
                }
            }
        }
    }

    #[test]
    fn contiguous_alpha_does_not_need_conversion_scratch() {
        let alpha = vec![0xabcd; 1023 * 300];
        let mut writes = 0;
        transfer(
            [1023, 300],
            1,
            &alpha,
            None,
            true,
            |_| panic!("contiguous alpha should be borrowed"),
            |y, rows, bytes| {
                writes += 1;
                assert_eq!((y, rows), (0, 300));
                assert_eq!(bytes.as_ptr(), alpha.as_ptr().cast::<u8>());
                assert_eq!(bytes.len(), alpha.len() * 2);
            },
        );
        assert_eq!(writes, 1);
    }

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
