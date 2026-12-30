//! Resource-only build step. Signing happens outside Cargo.
use std::{env, fs, io, path::PathBuf, process::Command};

const HOST: &str = "x86_64-pc-windows-msvc";
const BINARY: &str = "MouseDraw-Rust";

fn numbers<const N: usize>(value: &str) -> Option<[u16; N]> {
    let mut pieces = value.split('.');
    let mut parts = [0u16; N];
    for number in &mut parts {
        let token = pieces.next()?;
        if !token.bytes().all(|b| b.is_ascii_digit()) || (token.starts_with('0') && token.len() > 1) {
            return None;
        }
        *number = token.parse().ok()?;
    }
    pieces.next().is_none().then_some(parts)
}

// Choose the newest installed SDK numerically. Never run an rc.exe found
// relative to the checkout, the working directory or an ambient PATH.
fn sdk_compiler() -> io::Result<PathBuf> {
    let programs = env::var_os("ProgramFiles(x86)").map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("ProgramFiles(x86) is not an absolute path"))?;
    let bin = programs.join("Windows Kits").join("10").join("bin");
    fs::read_dir(&bin)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version = numbers::<4>(entry.file_name().to_str()?)?;
            let compiler = entry.path().join("x64").join("rc.exe");
            compiler.is_file().then_some((version, compiler))
        })
        .max_by_key(|(version, _)| *version)
        .map(|(_, file)| file)
        .ok_or_else(|| io::Error::other("Install the x64 Windows SDK Resource Compiler"))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=Cargo.toml");
    println!("cargo::rerun-if-changed=../../Cargo.toml");
    println!("cargo::rerun-if-env-changed=MOUSEDRAW_OFFICIAL");
    let official = match env::var("MOUSEDRAW_OFFICIAL") {
        Ok(flag) if flag == "1" => true,
        Ok(flag) if flag == "0" || flag.is_empty() => false,
        Err(env::VarError::NotPresent) => false,
        _ => return Err("MOUSEDRAW_OFFICIAL must be 0 or 1".into()),
    };
    let native_release = cfg!(all(windows, target_arch = "x86_64", target_env = "msvc"))
        && env::var("HOST")? == HOST
        && env::var("TARGET")? == HOST
        && env::var("PROFILE")? == "release";
    if !native_release {
        if official {
            return Err("Official Windows builds require native x64 MSVC release mode".into());
        }
        return Ok(());
    }
    let version = env::var("CARGO_PKG_VERSION")?;
    if version.len() > 128 || !version.bytes().all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c)) {
        return Err("Invalid Cargo version for Windows resource".into());
    }
    let base = version.split(['-', '+']).next().ok_or("Missing version")?;
    let [major, minor, patch] = numbers::<3>(base).ok_or("PE version must use three 16-bit integers")?;
    if official && base != version {
        return Err("Official releases require an exact X.Y.Z version".into());
    }
    let (product, flags, stem) = if official {
        ("MouseDraw Rust", 0, "official")
    } else {
        ("MouseDraw Rust Preview", 2, "preview")
    };
    let description = format!(r#"LANGUAGE 0x09, 0x01
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS {flags}L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "MouseDraw\0"
      VALUE "FileDescription", "{product}\0"
      VALUE "FileVersion", "{base}.0\0"
      VALUE "InternalName", "{BINARY}\0"
      VALUE "OriginalFilename", "{BINARY}.exe\0"
      VALUE "ProductName", "{product}\0"
      VALUE "ProductVersion", "{version}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#);
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("Missing output directory")?);
    if !out.is_absolute() {
        return Err("Expected an absolute Cargo output path".into());
    }
    let source = format!("mousedraw-{stem}.rc");
    let binary = format!("mousedraw-{stem}.res");
    let result = out.join(&binary);
    let link = result.to_str().ok_or("Non-Unicode link path")?;
    if link.contains(['\r','\n']) {
        return Err("Invalid link path".into());
    }
    let rc = sdk_compiler()?;
    fs::write(out.join(&source), description)?;
    let status = Command::new(rc)
        .current_dir(out)
        .args(["/nologo", "/fo", &binary, &source])
        .status()?;
    if !status.success() || result.metadata()?.len() == 0 {
        return Err("Windows SDK failed to generate the PE version resource".into());
    }
    println!("cargo::rustc-link-arg-bin={BINARY}={link}");
    Ok(())
}
