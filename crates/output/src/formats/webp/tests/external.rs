//! Optional second implementation check. All image data is synthetic and
//! lives in one automatically removed hosted-runner temporary directory.
use super::*;
use mousedraw_filters::icc::{Kind, Profile};
use std::{env, fs, process::Command};

#[test]
#[ignore = "GitHub-hosted Linux runner with preinstalled libwebp or Pillow"]
fn cross_decode() {
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("RUNNER_ENVIRONMENT").as_deref(), Ok("github-hosted"));
    assert_eq!(env::var("RUNNER_OS").as_deref(), Ok("Linux"));
    let base = env::var_os("RUNNER_TEMP").unwrap();
    let dir = tempfile::Builder::new().prefix("md-webp-").tempdir_in(base).unwrap();
    let dest = dir.path();
    let profile = Profile::builtin(Kind::P3).bytes().unwrap();
    let mut packet = metadata(&Settings {
        rights: "P3 proof & <alpha>".to_owned(), contact: "颜色检查".to_owned(),
        ..Default::default()
    });
    if packet.len() & 1 == 0 { packet.push(' '); }
    fs::write(dest.join("proof.icc"), &*profile).unwrap();
    fs::write(dest.join("proof.xmp"), packet.as_bytes()).unwrap();
    let mut cases = Vec::new();
    for (name, size, icc, xmp) in [
        ("hidden", [1, 1], false, false),
        ("opaque", [143, 97], true, false),
        ("gradient", [513, 517], false, true),
        ("noise", [257, 131], true, true),
        ("periodic", [2049, 25], true, true),
        ("flat", [8193, 1], false, false),
        ("wide", [16384, 1], true, true),
        ("tall", [1, 16384], true, true),
    ] {
        let [w, h] = size;
        let mut pixels: Vec<_> = (0..(w * h) as usize).map(|i| {
            let mut p = sample(i);
            match name {
                "hidden" => [255, 1, 171, 0],
                "opaque" => { p[3] = 255; p }
                "gradient" => {
                    let x = (i % w as usize) as u8;
                    let y = (i / w as usize) as u8;
                    [x, y, x.wrapping_add(y), x.wrapping_sub(y)]
                }
                "periodic" => sample(i % 73),
                "flat" => [0, 0, 0, 255],
                _ => p,
            }
        }).collect();
        fs::write(dest.join(format!("{name}.rgba")), pixels.as_flattened()).unwrap();
        let file = fs::File::create(dest.join(format!("{name}.webp"))).unwrap();
        encode(file, size, &mut pixels, if icc { &profile } else { &[] },
            if xmp { packet.as_bytes() } else { &[] }, &Context::standalone()).unwrap();
        cases.push(serde_json::json!({"name": name, "size": size, "icc": icc, "xmp": xmp}));
    }
    fs::write(dest.join("cases.json"), serde_json::to_vec(&cases).unwrap()).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/check-webp.py");
    let result = Command::new("python3").arg("-B").arg(script).arg(dest).status().unwrap();
    dir.close().unwrap();
    assert!(result.success());
}
