use crate::matrix::{
    DOCUMENTS, HOLD, INTERVAL_US, MOVES, PATH_WIDTH, PREDICTION_US, SAMPLES, SEED, ZOOM,
};
use crate::runner::{REPEATS, WARMUPS};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;

#[derive(Serialize)]
pub struct Stats {
    n: usize,
    p50_ns: u64,
    p95_ns: u64,
    p99_ns: u64,
    max_ns: u64,
    total_ns: u64,
}

impl Stats {
    /// Nearest rank, with a one-based ceil(p * n) index.
    pub fn new(mut values: Vec<u64>) -> Self {
        assert!(!values.is_empty());
        values.sort_unstable();
        let n = values.len();
        let rank = |percent: usize| values[(n * percent).div_ceil(100) - 1];
        Self {
            n,
            p50_ns: rank(50),
            p95_ns: rank(95),
            p99_ns: rank(99),
            max_ns: values[n - 1],
            total_ns: values.iter().sum(),
        }
    }
}

#[derive(Default)]
pub struct Measurements {
    pub preview_accepted: usize,
    pub raster_accepted: usize,
    times: BTreeMap<&'static str, Vec<u64>>,
}

impl Measurements {
    pub fn push(&mut self, label: &'static str, ns: u64) {
        self.times.entry(label).or_default().push(ns);
    }

    pub fn summarize(self) -> BTreeMap<&'static str, Stats> {
        assert_eq!(self.times.len(), 9);
        self.times
            .into_iter()
            .map(|(name, values)| {
                let count = if name.ends_with("_move") || name.ends_with("_predict") {
                    MOVES
                } else {
                    1
                };
                assert_eq!(values.len(), REPEATS * count);
                (name, Stats::new(values))
            })
            .collect()
    }
}

#[derive(Serialize)]
pub struct Row {
    pub preset: &'static str,
    pub width: u32,
    pub height: u32,
    pub zoom_percent: u32,
    pub brush_px: u32,
    pub measured_inputs_per_path: usize,
    pub preview_received: usize,
    pub raster_received: usize,
    pub real_dabs_per_trace: usize,
    pub predictive_dabs_per_trace: usize,
    pub pixels_changed: usize,
    pub rgba16_digest: String,
    pub rgba16_page_pixels_compared: usize,
    pub rgba16_mismatches: usize,
    pub page_payload_high_bytes: usize,
    pub cumulative_rss_high_bytes: Option<u64>,
    pub timing: BTreeMap<&'static str, Stats>,
}

/// The Linux kernel tracks high-water RSS throughout the process. Never
/// export the process status file, command line, host name or user identity.
pub fn peak_rss_bytes() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|s| s.strip_prefix("VmHWM:"))?;
    let mut fields = line.split_whitespace();
    let kb = fields.next()?.parse::<u64>().ok()?;
    if fields.next()? != "kB" {
        return None;
    }
    kb.checked_mul(1024)
}

#[derive(Serialize)]
struct Report<'a> {
    metadata: serde_json::Value,
    results: &'a [Row],
}

pub fn save(dir: &Path, rows: &[Row], wall_ns: u64, clock: Stats) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let parallelism = std::thread::available_parallelism().ok().map(|n| n.get());
    let meta = json!({
        "schema":"mousedraw.ink-bench/1",
        "version":env!("CARGO_PKG_VERSION"),
        "profile":"release",
        "os":std::env::consts::OS,
        "architecture":std::env::consts::ARCH,
        "available_parallelism":parallelism,
        "worker_threads":1,
        "case_count":rows.len(),
        "documents_px":DOCUMENTS,
        "zoom_percent":ZOOM,
        "reference_inclusive_warmups":WARMUPS,
        "measured_repeats":REPEATS,
        "seed_hex":format!("{SEED:016x}"),
        "samples_per_trace":SAMPLES,
        "moves_per_trace":MOVES,
        "interval_us":INTERVAL_US,
        "prediction_horizon_us":PREDICTION_US,
        "airbrush_stationary_samples":HOLD,
        "path_width_screen_px":PATH_WIDTH,
        "complete_matrix_wall_ns":wall_ns,
        "clock_probe":clock,
        "rss_peak_before_export_bytes":peak_rss_bytes(),
        "scope":"合成输入，单线程 CPU，内部计时。每笔包含落笔、48 次移动与抬笔，按逻辑时间尽快重放。",
        "limitations":"未测实体笔、屏幕延迟、GPU、刷新率、消息队列、图层合成、撤销或存盘。结果不能推算真机帧率或新旧提速比例。",
        "surface":"直通道 RGBA16 稀疏页，每页 128 × 128。文档尺寸用于边界和页索引，只有实际触及的页面写入私有副本。缩放改变轨迹和防抖比例。",
        "preview":"PreviewSampler 只生成几何和动态参数。preview_predict 单独测量短期预测，正式栅格不接收预测点。",
        "raster":"Stroke 正式路径计时包含输入滤波、采样、笔迹栅格和页读写。未单独分离像素循环。",
        "timing":"down 含笔刷复制、构造与首点。move 是每次真实移动。lift 是末点和 finish 的计时之和。trace 是各真实阶段计时之和，排除预测和校验。",
        "rank":"纳秒。最近秩为 ceil(p × N)。未减计时器成本，小样本尾部分位通常等于峰值。",
        "validation":"逐点检查时间和压力，静止喷枪检查每个脉冲。逐印章核对预览与正式动态。将 37 像素分行参考与常规分行的实际 RGBA16 原通道逐一比较，差异触发失败。摘要只作标识。",
        "memory":"page_payload_high_bytes 仅含一次正式绘制动态私有页像素。RSS 是 Linux 进程启动以来累计峰值，含参考页、分配器和框架。不可用时留空。",
    });
    let mut out = BufWriter::new(File::create(dir.join("ink-bench.json"))?);
    serde_json::to_writer_pretty(
        &mut out,
        &Report {
            metadata: meta,
            results: rows,
        },
    )?;
    writeln!(out)?;
    out.flush()?;
    let mut tsv = BufWriter::new(File::create(dir.join("ink-bench.tsv"))?);
    writeln!(
        tsv,
        concat!(
            "preset\twidth\theight\tzoom_percent\tbrush_px\tmetric\tn\tp50_ns\tp95_ns\tp99_ns\tmax_ns\ttotal_ns",
            "\tmeasured_inputs_per_path\tpreview_received\traster_received\treal_dabs_per_trace\tpredictive_dabs_per_trace",
            "\tpixels_changed\trgba16_digest\trgba16_page_pixels_compared\trgba16_mismatches\tpage_payload_high_bytes\tcumulative_rss_high_bytes"
        )
    )?;
    for row in rows {
        let peak = row
            .cumulative_rss_high_bytes
            .map(|n| n.to_string())
            .unwrap_or_default();
        for (label, s) in &row.timing {
            write!(
                tsv,
                "{}\t{}\t{}\t{}\t{}\t{}",
                row.preset, row.width, row.height, row.zoom_percent, row.brush_px, label
            )?;
            write!(
                tsv,
                "\t{}\t{}\t{}\t{}\t{}\t{}",
                s.n, s.p50_ns, s.p95_ns, s.p99_ns, s.max_ns, s.total_ns
            )?;
            write!(
                tsv,
                "\t{}\t{}\t{}\t{}\t{}",
                row.measured_inputs_per_path,
                row.preview_received,
                row.raster_received,
                row.real_dabs_per_trace,
                row.predictive_dabs_per_trace
            )?;
            writeln!(
                tsv,
                "\t{}\t{}\t{}\t{}\t{}\t{}",
                row.pixels_changed,
                row.rgba16_digest,
                row.rgba16_page_pixels_compared,
                row.rgba16_mismatches,
                row.page_payload_high_bytes,
                peak
            )?;
        }
    }
    tsv.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank_uses_the_lower_middle_and_retains_the_peak() {
        let sample = Stats::new((1..=100).rev().collect());
        assert_eq!(
            [sample.p50_ns, sample.p95_ns, sample.p99_ns, sample.max_ns],
            [50, 95, 99, 100]
        );
    }
}
