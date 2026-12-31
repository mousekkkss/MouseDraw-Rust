//! Compare lossless row encoding. No file-system time or project input.
use std::{io::{Cursor, Write}, time::Instant};
use png::{Compression, DeflateCompression};

const W: u32 = 1536;
const H: u32 = 768;

fn pixels(kind: u32, high: bool) -> Vec<u8> {
    let mut seed = 57812341u32;
    let mut bytes = Vec::with_capacity((W * H * 8) as usize);
    for y in 0..H {
        for x in 0..W {
            let mut noise = || {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed >> 16
            };
            let c = match kind {
                0 => [61323, 59131, 62711, 65535],
                1 => if (x / 128 + y / 128) % 11 == 0 {
                    [1, 2534, 799, noise()]
                } else { [0; 4] },
                2 => [x * 31, y * 73, (x + y) * 28, 65535],
                3 => [43873, 8721, 22133, noise()],
                4 => [noise(), noise(), noise(), 65535],
                _ => [noise(), noise(), noise(), noise()],
            };
            for v in c {
                if high { bytes.extend_from_slice(&(v as u16).to_be_bytes()); }
                else { bytes.push((v >> 8) as u8); }
            }
        }
    }
    bytes
}

fn encode(bytes: &[u8], high: bool, mode: usize) -> Vec<u8> {
    let mut png = Vec::new();
    let mut enc = png::Encoder::new(&mut png, W, H);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(if high { png::BitDepth::Sixteen } else { png::BitDepth::Eight });
    match mode {
        0 => (),
        1 => enc.set_deflate_compression(DeflateCompression::Level(1)),
        2 => enc.set_compression(Compression::Fast),
        3 => enc.set_compression(Compression::Fastest),
        4 => enc.set_compression(Compression::NoCompression),
        5 => {
            enc.set_filter(png::Filter::Sub);
            enc.set_deflate_compression(DeflateCompression::Level(1));
        }
        6..=10 => enc.set_deflate_compression(DeflateCompression::Level((mode - 4) as u8)),
        _ => unreachable!()
    }
    let mut writer = enc.write_header().unwrap();
    let mut stream = writer.stream_writer().unwrap();
    for row in bytes.chunks_exact(bytes.len() / H as usize) { stream.write_all(row).unwrap(); }
    stream.finish().unwrap();
    writer.finish().unwrap();
    png
}

#[test]
#[ignore = "manual lossless encoding comparison"]
fn compare_streamed_rgba_exports() {
    for high in [false, true] {
        for kind in 0..6 {
            let data = pixels(kind, high);
            let mut stats = [[0u128; 3]; 11];
            let mut lengths = [0usize; 11];
            let mut read = vec![0; data.len()];
            for i in 0..3 {
                for j in 0..11 {
                    let mode = (j + i * 4) % 11;
                    let now = Instant::now();
                    let png = encode(&data, high, mode);
                    stats[mode][i] = now.elapsed().as_micros();
                    lengths[mode] = png.len();
                    let info = png::Decoder::new(Cursor::new(&png)).read_info().unwrap()
                        .next_frame(&mut read).unwrap();
                    assert_eq!(info.buffer_size(), data.len());
                    assert!(read == data);
                    read.fill(187);
                }
            }
            let medians = stats.map(|mut values| { values.sort_unstable(); values[1] });
            println!("rgba_export {high} {kind} {medians:?} {lengths:?}");
        }
    }
}
