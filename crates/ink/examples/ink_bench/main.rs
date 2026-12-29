//! Standalone, deterministic CPU benchmark for a release CI runner.
//! cargo run --locked --release -p mousedraw-ink --example ink_bench -- target/ink-bench
//!
//! No files, private presets, recorded inputs or display server are needed.
//! A case is published only if every real sample and RGBA16 check succeeds.

#![forbid(unsafe_code)]
#![recursion_limit = "256"]

mod matrix;
mod report;
mod runner;
mod surface;

use matrix::{DOCUMENTS, Trial, ZOOM};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if cfg!(debug_assertions) {
        return Err("ink_bench requires a release build".into());
    }
    let mut args = std::env::args_os().skip(1);
    let output = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/ink-bench"));
    if args.next().is_some() {
        return Err("only one optional output directory is accepted".into());
    }
    let clock = report::Stats::new(
        (0..1024)
            .map(|_| runner::elapsed_ns(Instant::now()))
            .collect(),
    );
    let base = surface::substrate();
    let presets = matrix::presets();
    let total = presets.len() * DOCUMENTS.len() * ZOOM.len();
    let mut rows = Vec::with_capacity(total);
    let start = Instant::now();
    for size in DOCUMENTS {
        for &zoom in &ZOOM {
            for preset in &presets {
                let trial = Trial::new(preset, size, zoom);
                rows.push(trial.measure(&base));
            }
        }
        println!(
            "{} × {} verified, {}/{} cases",
            size[0],
            size[1],
            rows.len(),
            total
        );
    }
    assert_eq!(rows.len(), total);
    let duration = runner::elapsed_ns(start);
    report::save(&output, &rows, duration, clock)?;
    println!(
        "{} synthetic CPU cases in {:.3} s. Output ink-bench.json and ink-bench.tsv",
        total,
        duration as f64 / 1e9
    );
    Ok(())
}
