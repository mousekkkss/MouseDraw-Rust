use super::super::{Result, err};
use std::io::{Read, Seek, SeekFrom};

pub const EXTENSIONS: &[&str] = &[
    "raw", "dng", "cr2", "cr3", "crw", "nef", "nrw", "arw", "sr2", "srf", "arq", "raf", "rw2",
    "rwl", "orf", "ori", "pef", "srw", "mrw", "iiq", "mos", "3fr", "fff", "kdc", "dcr", "dcs",
    "erf", "mef", "x3f", "ari",
];
pub fn extension(s: &str) -> bool {
    EXTENSIONS.iter().any(|x| s.eq_ignore_ascii_case(x))
}

// Some system pickers provide an opaque name. A camera make tag alone
// is common on regular TIFFs. Require explicit DNG, CFA, or LinearRaw tags.
// Never accept the thumbnail IFD of a known camera file as the document.
pub(super) fn has_sensor(r: &mut (impl Read + Seek), tag: [u8; 8]) -> Result<bool> {
    if &tag == b"ARRI\x12\x34\x56\x78" || tag.starts_with(b"IIRS") {
        return Ok(true);
    }
    if matches!(&tag[..2], b"II" | b"MM") && &tag[6..] == b"HE" {
        let mut suffix = [0u8; 6];
        r.seek(SeekFrom::Start(8)).map_err(err)?;
        let crw = r.read_exact(&mut suffix).is_ok() && &suffix == b"APCCDR";
        r.rewind().map_err(err)?;
        if crw {
            return Ok(true);
        }
    }
    if tag.starts_with(b"FUJIFILM")
        || tag.starts_with(b"IIU\0")
        || tag.starts_with(b"IIRO")
        || tag.starts_with(b"MMOR")
        || tag.starts_with(b"FOVb")
        || tag.starts_with(b"\0MRM")
    {
        return Ok(true);
    }
    if &tag[4..] == b"ftyp" {
        let mut codec = [0u8; 4];
        r.seek(SeekFrom::Start(8)).map_err(err)?;
        let ok = r.read_exact(&mut codec).is_ok() && matches!(&codec, b"crx " | b"cr3 ");
        r.rewind().map_err(err)?;
        return Ok(ok);
    }
    let little = tag.starts_with(b"II*\0");
    if !little && !tag.starts_with(b"MM\0*") {
        return Ok(false);
    }
    let word = |b: [u8; 2]| {
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let long = |b: [u8; 4]| {
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let header = long(tag[4..8].try_into().unwrap());
    let mut prefix = [0u8; 4];
    r.seek(SeekFrom::Start(8)).map_err(err)?;
    let cr2 = r.read_exact(&mut prefix).is_ok() && prefix == *b"CR\x02\0";
    let mut inspect = || -> Result<bool> {
        if cr2 {
            return Ok(true);
        }
        // Camera TIFFs can put an RGB proxy at the root and the full
        // sensor in a SubIFD. Follow only that tag, never MakerNotes or
        // private metadata, and cap the total work even for cyclic graphs.
        let mut todo = std::collections::VecDeque::from([(header, 0u8)]);
        let mut seen = std::collections::BTreeSet::new();
        let mut allowance = 8192usize;
        let mut arrays = 16;
        while let Some((offset, depth)) = todo.pop_front() {
            if offset < 8 || seen.len() >= 16 || !seen.insert(offset) {
                continue;
            }
            r.seek(SeekFrom::Start(offset.into())).map_err(err)?;
            let mut count = [0u8; 2];
            if r.read_exact(&mut count).is_err() {
                continue;
            }
            let n = word(count) as usize;
            if n == 0 || n > 4096 || n > allowance {
                continue;
            }
            allowance -= n;
            let mut directory = vec![0u8; n * 12];
            if r.read_exact(&mut directory).is_err() {
                continue;
            }
            for entry in directory.chunks_exact(12) {
                let ty = word([entry[2], entry[3]]);
                let len = long(entry[4..8].try_into().unwrap());
                let value = long(entry[8..12].try_into().unwrap());
                match word([entry[0], entry[1]]) {
                    50706 if ty == 1 && len == 4 => return Ok(true),
                    262 if ty == 3
                        && len == 1
                        && matches!(word([entry[8], entry[9]]), 32803 | 34892) =>
                    {
                        return Ok(true);
                    }
                    330 if matches!(ty, 4 | 13)
                        && depth < 3
                        && arrays > 0
                        && (1..=16).contains(&len) =>
                    {
                        arrays -= 1;
                        if len == 1 {
                            todo.push_back((value, depth + 1));
                            continue;
                        }
                        if value < 8 {
                            continue;
                        }
                        let mut list = [0u8; 64];
                        let offsets = &mut list[..4 * len as usize];
                        r.seek(SeekFrom::Start(value.into())).map_err(err)?;
                        if r.read_exact(offsets).is_err() {
                            continue;
                        }
                        for b in offsets.chunks_exact(4) {
                            todo.push_back((long(b.try_into().unwrap()), depth + 1));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(false)
    };
    let found = inspect();
    r.rewind().map_err(err)?;
    found
}

/// A conservative name for exporting an original camera attachment.
/// An incidental EXIF camera make on a regular TIFF must not relabel it.
pub fn detected_extension(data: &[u8]) -> Option<&'static str> {
    let head = data.get(..8)?.try_into().ok()?;
    if !has_sensor(&mut std::io::Cursor::new(data), head).ok()? {
        return None;
    }
    let name = flashraw::supports(data).map(|f| f.name()).unwrap_or("RAW");
    Some(
        EXTENSIONS
            .iter()
            .copied()
            .find(|ext| ext.eq_ignore_ascii_case(name))
            .unwrap_or("raw"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn a_thumbnail_can_point_to_raw_subdirectories_but_never_infinite_work() {
        for little in [true, false] {
            let short = |v: u16| {
                if little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            };
            let long = |v: u32| {
                if little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            };
            let mut file = vec![0u8; 160];
            file[0..2].copy_from_slice(if little { b"II" } else { b"MM" });
            file[2..4].copy_from_slice(&short(42));
            file[4..8].copy_from_slice(&long(8));
            let head = file[..8].try_into().unwrap();
            file[8..10].copy_from_slice(&short(1));
            file[10..12].copy_from_slice(&short(330));
            file[12..14].copy_from_slice(&short(13));
            file[14..18].copy_from_slice(&long(2));
            file[18..22].copy_from_slice(&long(50));
            file[50..54].copy_from_slice(&long(8));
            file[54..58].copy_from_slice(&long(92));
            file[92..94].copy_from_slice(&short(1));
            file[94..96].copy_from_slice(&short(262));
            file[96..98].copy_from_slice(&short(3));
            file[98..102].copy_from_slice(&long(1));
            file[102..104].copy_from_slice(&short(32803));
            let mut r = Cursor::new(&file);
            assert!(has_sensor(&mut r, head).unwrap());
            assert_eq!(r.position(), 0);
            file[102..104].copy_from_slice(&short(2));
            assert!(detected_extension(&file).is_none());
            file[14..18].copy_from_slice(&long(u32::MAX));
            assert!(!has_sensor(&mut Cursor::new(&file), head).unwrap());
        }
    }
}
