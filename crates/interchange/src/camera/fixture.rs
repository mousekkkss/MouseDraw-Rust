// A generated 16-bit RGGB sensor, including a sharp luminance boundary,
// two green sites and deliberately varying low-order bits. No image assets.
pub fn dng(o: u16) -> Vec<u8> {
    const W: u32 = 128;
    const H: u32 = 80;
    let strip = 2048u32;
    let short = |v: u16| v.to_le_bytes().to_vec();
    let long = |v: u32| v.to_le_bytes().to_vec();
    let rational = |numbers: &[i32], den: i32| {
        numbers
            .iter()
            .flat_map(|v| v.to_le_bytes().into_iter().chain(den.to_le_bytes()))
            .collect::<Vec<_>>()
    };
    let entries: Vec<(u16, u16, u32, Vec<u8>)> = vec![
        (254, 4, 1, long(0)),
        (256, 4, 1, long(W)),
        (257, 4, 1, long(H)),
        (258, 3, 1, short(16)),
        (259, 3, 1, short(1)),
        (262, 3, 1, short(32803)),
        (271, 2, 10, b"Synthetic\0".to_vec()),
        (272, 2, 9, b"Gradient\0".to_vec()),
        (273, 4, 1, long(strip)),
        (274, 3, 1, short(o)),
        (277, 3, 1, short(1)),
        (278, 4, 1, long(H)),
        (279, 4, 1, long(W * H * 2)),
        (284, 3, 1, short(1)),
        (33421, 3, 2, vec![2, 0, 2, 0]),
        (33422, 1, 4, vec![0, 1, 1, 2]),
        (50706, 1, 4, vec![1, 4, 0, 0]),
        (50707, 1, 4, vec![1, 1, 0, 0]),
        (50708, 2, 19, b"Synthetic Gradient\0".to_vec()),
        (50710, 1, 3, vec![0, 1, 2]),
        (50711, 3, 1, short(1)),
        (50714, 3, 1, short(0)),
        (50717, 4, 1, long(65535)),
        (
            50721,
            10,
            9,
            rational(
                &[32404, -15371, -4985, -9693, 18760, 415, 556, -2040, 10572],
                10000,
            ),
        ),
        (50728, 5, 3, rational(&[1, 1, 1], 1)),
        (50778, 3, 1, short(21)),
    ];
    let mut file = vec![0u8; strip as usize];
    file[..8].copy_from_slice(b"II*\0\x08\0\0\0");
    file[8..10].copy_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut more = 10 + 12 * entries.len() + 4;
    for (i, (id, kind, count, data)) in entries.into_iter().enumerate() {
        let j = 10 + 12 * i;
        file[j..j + 2].copy_from_slice(&short(id));
        file[j + 2..j + 4].copy_from_slice(&short(kind));
        file[j + 4..j + 8].copy_from_slice(&long(count));
        let start = if data.len() <= 4 {
            j + 8
        } else {
            file[j + 8..j + 12].copy_from_slice(&long(more as u32));
            let start = more;
            more += data.len().next_multiple_of(4);
            start
        };
        file[start..start + data.len()].copy_from_slice(&data);
    }
    for y in 0..H {
        for x in 0..W {
            let sample = if x < 64 { 3000 } else { 26000 } + x * 31 + y * 29;
            file.extend_from_slice(&(sample as u16).to_le_bytes());
        }
    }
    file
}
