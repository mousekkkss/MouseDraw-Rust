use super::*;
use crate::dock::colors::Colors;
use crate::dock::colors::library::{Catalog, Kind, Native};

fn study() -> Book {
    let mut book = Book::plain("配色练习", &[]);
    for (i, native) in [
        Native::Rgb([0.97, 0.43, 0.17]),
        Native::Gray(0.78),
        Native::Cmyk([0.36, 0.22, 0.94, 0.2]),
        Native::Lab([0.68, -24.5, 32.25]),
        Native::Hsb([0.81, 0.38, 0.77]),
        Native::WideCmyk([0.55, 0.46, 0.82, 0.07]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut chip = Chip::pigment(native, format!("样本 🟣 {i}")).unwrap();
        if i < 4 {
            chip.groups.push("底色".into());
        }
        if i == 1 {
            chip.groups.push("中性".into());
            chip.kind = Kind::Spot;
        }
        if i == 3 {
            chip.kind = Kind::Global;
        }
        if i == 4 {
            chip.transparent = true;
        }
        book.colors.push(chip);
    }
    book
}

#[test]
fn ase_sample_is_big_endian_and_rejects_bad_lengths_floats_and_groups() {
    // One independently specified ASE 1.0 RGB spot sample, UTF-16BE "R".
    let bytes=b"ASEF\0\x01\0\0\0\0\0\x01\0\x01\0\0\0\x18\0\x02\0R\0\0RGB \x3f\x80\0\0\0\0\0\0\0\0\0\0\0\x01";
    let set = decode(Format::Ase, "样本", bytes).unwrap();
    assert_eq!(set.colors[0].name, "R");
    assert_eq!(set.colors[0].kind, Kind::Spot);
    assert_eq!(set.colors[0].rgb, [255, 0, 0]);
    assert_eq!(encode(Format::Ase, set).unwrap(), bytes);
    for cut in 0..bytes.len() {
        assert!(decode(Format::Ase, "样本", &bytes[..cut]).is_err());
    }
    let mut bad = bytes.to_vec();
    bad[28..32].copy_from_slice(&f32::NAN.to_be_bytes());
    assert!(decode(Format::Ase, "样本", &bad).is_err());
    let mut bad = bytes.to_vec();
    bad[18..20].copy_from_slice(&u16::MAX.to_be_bytes());
    assert!(decode(Format::Ase, "样本", &bad).is_err());
    let mut bad = bytes.to_vec();
    bad[20..22].copy_from_slice(&0xd800u16.to_be_bytes());
    assert!(decode(Format::Ase, "样本", &bad).is_err());
    let mut bad = bytes.to_vec();
    bad[11] = 2;
    bad.extend_from_slice(b"\xc0\x02\0\0\0\0");
    assert!(decode(Format::Ase, "样本", &bad).is_err());
}

#[test]
fn named_channels_groups_and_ink_types_survive_their_supported_formats() {
    let sample = study();
    for format in Format::ALL {
        let data = encode(format, sample.clone()).unwrap();
        let restored = decode(format, "示例", &data).unwrap();
        assert_eq!(restored.colors.len(), sample.colors.len());
        for (i, (old, new)) in sample.colors.iter().zip(&restored.colors).enumerate() {
            assert!(
                old.rgb.iter().zip(new.rgb).all(|(x, y)| x.abs_diff(y) <= 1),
                "{format:?} {i}"
            );
            if matches!(
                format,
                Format::Aco | Format::Ase | Format::Gpl | Format::Json
            ) {
                assert_eq!(new.name, old.name);
            }
            if matches!(format, Format::Ase | Format::Json) {
                assert_eq!(new.groups, old.groups);
                assert_eq!(new.kind, old.kind);
            }
            if matches!(format, Format::Act | Format::Json) {
                assert_eq!(new.transparent, old.transparent);
            }
        }
        if format == Format::Json {
            assert_eq!(restored, sample);
        }
        if format == Format::Aco {
            assert!(matches!(restored.colors[4].native, Some(Native::Hsb(_))));
            assert!(matches!(
                restored.colors[5].native,
                Some(Native::WideCmyk(_))
            ));
            let split = 4 + 10 * sample.colors.len();
            assert_eq!(
                decode(format, "甲", &data[..split]).unwrap().colors.len(),
                sample.colors.len()
            );
            assert_eq!(
                decode(format, "乙", &data[split..]).unwrap().colors,
                restored.colors
            );
            let mut damaged = data.clone();
            damaged[split + 14..split + 18].copy_from_slice(&u32::MAX.to_be_bytes());
            assert!(decode(format, "丙", &damaged).is_err());
        }
    }
    assert_eq!(Native::Lab([1., 0., 0.]).rgb().unwrap(), [255; 3]);
    assert_eq!(Native::Lab([0., 0., 0.]).rgb().unwrap(), [0; 3]);
    assert!(Native::Gray(f32::NAN).rgb().is_err());
}

#[test]
fn invalid_tables_and_text_never_return_a_partial_set() {
    for (format, text) in [
        (Format::Pal, "JASC-PAL\n0100\n2\n1 2 3"),
        (Format::Pal, "JASC-PAL\n0100\n1\n1 2 3 4"),
        (Format::Gpl, "GIMP Palette\n10 20 30 first\n4 5 256 second"),
        (Format::Hex, "#aaff11\n#abcdef\n#gg0000"),
        (Format::Json, "[\"#00ABCD\", \"invalid\"]"),
    ] {
        assert!(decode(format, "样本", text.as_bytes()).is_err());
    }
    assert!(decode(Format::Act, "样本", &[0; 767]).is_err());
    let mut too_many = Book::plain("超限", &vec![[31; 3]; 257]);
    assert!(encode(Format::Act, too_many.clone()).is_err());
    too_many.colors.truncate(2);
    for chip in &mut too_many.colors {
        chip.transparent = true;
    }
    assert!(encode(Format::Act, too_many).is_err());
    let text = "#010203\n".repeat(MAX_SET + 1);
    assert!(decode(Format::Hex, "超限", text.as_bytes()).is_err());
    let json = decode(Format::Json, "示例", br##"["#aaff11","#00CCDD"]"##).unwrap();
    assert_eq!(json.colors[1].rgb, [0, 204, 221]);
}

#[test]
fn capacity_and_name_collisions_do_not_replace_a_book() {
    let mut catalog = Catalog::default();
    let book = Book::plain("配色", &vec![[127, 21, 46]; MAX_SET]);
    for _ in 0..4 {
        catalog.add(book.clone()).unwrap();
    }
    assert_eq!(catalog.total(), 8192);
    assert_ne!(catalog.sets[0].name, catalog.sets[3].name);
    let snapshot = catalog.clone();
    assert!(catalog.add(study()).is_err());
    assert!(catalog.push([1; 3], false).is_err());
    assert_eq!(catalog, snapshot);
    let data = serde_json::to_vec(&catalog).unwrap();
    assert_eq!(Catalog::decode(&data).unwrap(), catalog);
    assert!(Catalog::decode(&data[..data.len() - 1]).is_err());
}

#[test]
fn export_uses_exclusive_creation_including_extension_completion() {
    let folder = tempfile::tempdir().unwrap();
    let base = folder.path().join("晴天");
    let path = save(base.clone(), Format::Ase, study()).unwrap();
    let data = std::fs::read(&path).unwrap();
    assert!(path.ends_with("晴天.ase"));
    assert!(save(base, Format::Ase, Book::plain("另一组", &[[1; 3]])).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert!(save(folder.path().join("格式错误.aco"), Format::Gpl, study()).is_err());
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn chooser_cancel_and_bad_import_do_not_change_local_colors_even_outside_the_canvas() {
    let folder = tempfile::tempdir().unwrap();
    let damaged = folder.path().join("broken.ase");
    std::fs::write(&damaged, b"ASEF").unwrap();
    let mut desk = Desk::new(PathBuf::new(), false, None);
    desk.gallery.open = true;
    let mut colors = Colors::default();
    colors.library.append(study()).unwrap();
    let before = colors.library.data.clone();
    let mut quick = vec![[12, 34, 56]];
    colors.file(Some(damaged.clone()));
    assert!(!colors.busy());
    colors.request_import(&mut desk);
    assert!(colors.importing());
    colors.file(None);
    assert!(!colors.busy());
    for (file, expected) in [
        (damaged, 1),
        (
            save(folder.path().join("sample"), Format::Aco, study()).unwrap(),
            2,
        ),
    ] {
        colors.request_import(&mut desk);
        colors.file(Some(file));
        colors.tick_files(&mut desk, &mut quick);
        if let Some(task) = colors.transfer.task.as_mut() {
            task.handle.take().unwrap().join().unwrap();
        }
        colors.tick_files(&mut desk, &mut quick);
        assert!(!colors.busy());
        assert_eq!(colors.library.data.sets.len(), expected);
        assert_eq!(colors.library.data.sets[0], before.sets[0]);
    }
    assert_eq!(quick, [[12, 34, 56]]);
    assert!(desk.gallery.open && !desk.editor.unsaved());
}
