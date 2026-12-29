use super::super::{Budget, Parse, mask};
use super::descriptor::Reader;
use mousedraw_ink::Texture;

const RLE: &str = "ABR 压缩行数据损坏";

fn unpack(row: &[u8], target: &mut [u8]) -> Parse<()> {
    let mut src = Reader(row);
    let mut pos = 0;
    while !src.0.is_empty() {
        let code = src.byte()?;
        match code {
            0..=127 => {
                let count = code as usize + 1;
                let span = target.get_mut(pos..pos + count).ok_or(RLE)?;
                span.copy_from_slice(src.take(count)?);
                pos += count;
            }
            128 => {}
            _ => {
                let count = 257 - code as usize;
                target
                    .get_mut(pos..pos + count)
                    .ok_or(RLE)?
                    .fill(src.byte()?);
                pos += count;
            }
        }
    }
    if pos != target.len() {
        return Err(RLE.into());
    }
    Ok(())
}

fn plane(
    data: &mut Reader<'_>,
    width: u32,
    height: u32,
    depth: u16,
    compression: u8,
    budget: &mut Budget,
) -> Parse<Vec<u16>> {
    if !matches!(depth, 8 | 16 | 32) || compression > 1 {
        return Err("ABR 位深或像素压缩方式不受支持".into());
    }
    let count = budget.pixels(width, height)?;
    let row_size = (depth as usize / 8) * width as usize;
    let rows = height as usize;
    let compressed = compression == 1;
    let mut table = Reader(if compressed {
        data.take(rows * 2)?
    } else {
        &[]
    });
    if (!compressed && data.0.len() < rows * row_size)
        || (compressed && data.0.len() < rows * row_size.div_ceil(128) * 2)
    {
        return Err("ABR 像素与图像尺寸不匹配".into());
    }
    let mut result = Vec::with_capacity(count);
    let mut scratch = vec![0; row_size];
    for _ in 0..rows {
        let row = if compressed {
            unpack(data.take(table.word()? as usize)?, &mut scratch)?;
            &scratch[..]
        } else {
            data.take(row_size)?
        };
        match depth {
            8 => result.extend(row.iter().map(|&v| u16::from(v) * 257)),
            16 => result.extend(
                row.chunks_exact(2)
                    .map(|v| u16::from_be_bytes([v[0], v[1]])),
            ),
            _ => {
                for bytes in row.chunks_exact(4) {
                    let value = f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    if !value.is_finite() {
                        return Err("ABR 浮点通道无效".into());
                    }
                    result.push((value.clamp(0.0, 1.0) * 65535.0).round() as u16);
                }
            }
        }
    }
    if depth == 16 && result.iter().all(|v| *v <= 32768) {
        // Photoshop's native 16-bit range includes both 0 and 32768.
        for value in &mut result {
            *value = ((u32::from(*value) * 65535 + 16384) / 32768) as u16;
        }
    }
    Ok(result)
}

pub(super) fn sample(data: &mut Reader<'_>, budget: &mut Budget) -> Parse<Texture> {
    let (_, _, w, h) = data.rect()?;
    let bits = data.word()?;
    let compression = data.byte()?;
    let values = plane(data, w, h, bits, compression, budget)?;
    mask::texture(w, h, values)
}

pub(super) fn pattern(data: &mut Reader<'_>, budget: &mut Budget) -> Parse<(String, Texture)> {
    if data.len()? != 1 {
        return Err("ABR 图案版本不受支持".into());
    }
    let mode = data.len()?;
    let colors = match mode {
        1 | 2 => 1,
        3 => 3,
        4 => 4,
        _ => return Err("ABR 图案色彩模式不受支持".into()),
    };
    data.take(4)?;
    data.unicode()?;
    let id = data.ascii()?;
    let palette = if mode == 2 {
        let table = data.take(768)?;
        if !data.0.starts_with(&3u32.to_be_bytes()) {
            data.take(4)?;
        }
        Some(table)
    } else {
        None
    };
    if data.len()? != 3 {
        return Err("ABR 图案通道版本不受支持".into());
    }
    let declared = data.len()?;
    if declared > data.0.len() {
        return Err("ABR 图案数据不完整".into());
    }
    let (left, top, width, height) = data.rect()?;
    let channels = data.len()?;
    if channels > 64 {
        return Err("ABR 图案通道过多".into());
    }
    let area = budget.pixels(width, height)?;
    let mut mix = vec![0_u32; area];
    let mut current = 0;
    for _ in 0..channels + 2 {
        if data.0.is_empty() {
            break;
        }
        if data.len()? == 0 {
            continue;
        }
        let mut chunk = data.block(false)?;
        if chunk.0.is_empty() || current > colors {
            continue;
        }
        let src_bits = chunk.len()?;
        let (x, y, w, h) = chunk.rect()?;
        let bits = chunk.word()?;
        let bits = if matches!(bits, 8 | 16 | 32) {
            bits
        } else {
            u16::try_from(src_bits).unwrap_or(0)
        };
        let compression = chunk.byte()?;
        let x = u32::try_from(i64::from(x) - i64::from(left)).map_err(|_| "ABR 图案横向越界")?;
        let y = u32::try_from(i64::from(y) - i64::from(top)).map_err(|_| "ABR 图案纵向越界")?;
        if x >= width || y >= height || w > width - x || h > height - y {
            return Err("ABR 图案通道超出边界".into());
        }
        let values = plane(&mut chunk, w, h, bits, compression, budget)?;
        for (index, &value) in values.iter().enumerate() {
            let column = index as u32 % w;
            let row = index as u32 / w;
            let output = &mut mix[((y + row) * width + x + column) as usize];
            let v = u32::from(value);
            if current == colors || (mode == 4 && current == 3) {
                *output = ((u64::from(*output) * u64::from(value) + 32767) / 65535) as u32;
            } else if let Some(table) = palette {
                let start = (v / 257) as usize * 3;
                *output = (u32::from(table[start]) * 299
                    + u32::from(table[start + 1]) * 587
                    + u32::from(table[start + 2]) * 114)
                    * 257;
            } else if colors == 1 {
                *output = v * 1000;
            } else {
                *output += [299, 587, 114][current] * v;
            }
        }
        current += 1;
    }
    if current < colors {
        return Err("ABR 图案缺少色彩通道".into());
    }
    let values = mix.into_iter().map(|v| ((v + 500) / 1000) as u16).collect();
    Ok((id, mask::texture(width, height, values)?))
}
