//! A large 8-bit MDS 1 can still reopen in the Android WebView when
//! ordinary paint layers stay in the tiled store instead of live bitmaps.
use super::*;

fn enabled(v:&Value)->bool {
    !matches!(v,Value::Null | Value::Bool(false))
}

fn plain_folder(group:&Value)->bool {
    group["mask"].is_null()
        && !enabled(&group["style"])
        && !enabled(&group["clip"])
        && (group["blend"].is_null() || group["blend"]=="pass")
        && ["opacity","fillOpacity"].iter().all(|&k|group[k].is_null() || group[k].as_f64()==Some(1.))
}

pub(super) fn deferred(root:&Value, area:u64, physical:usize)->Result<bool> {
    if root["depth"]!=8 || area<1_000_000 || !manifest::list(root,"groups")?.iter().all(plain_folder) {
        return Ok(false);
    }
    // Margins use a second, full logical pixel check independent of lazy
    // tiles. Here the full 8-bit area already exceeds the desktop cap.
    if root["margins"].as_object().is_some_and(|m|!m.is_empty()) {
        return Ok(false);
    }
    let mut resident=physical+2; // the current surface and its composite
    let mut clipping=false;
    for layer in manifest::list(root,"layers")?.iter().rev() {
        let clip=enabled(&layer["clip"]);
        let blend=matches!(layer["blend"].as_str(), Some("dissolve"|"linear-burn"|"darker-color"
            |"lighter-color"|"vivid-light"|"linear-light"|"pin-light"|"hard-mix"|"subtract"|"divide"));
        let raster=layer["mask"].is_null() && ["vectorMask","style","adjustment"]
            .iter().all(|&k|!enabled(&layer[k]));
        if raster && !blend && !clipping && !clip {
            resident=resident.checked_sub(1).ok_or(INVALID)?;
        }
        clipping=clip;
    }
    Ok(resident.max(2) as u64*area<=108_000_000)
}
