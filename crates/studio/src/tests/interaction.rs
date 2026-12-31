//! This measures preparation of real interactions, including event routing,
//! widget layout, sparse view selection, draw callbacks and tessellation.
//! There is deliberately no device submission, vblank or display timing.
use super::*;
use crate::shell::Mode;
use egui::{Pos2, vec2};
use mousedraw_canvas::{Depth, Document, Editor, Tool};
use crate::ui::tray::Page;
use serde::Serialize;
use std::time::Instant;

#[derive(Debug, Serialize)]
struct Tail {
    p50_us: u64,
    p95_us: u64,
    p99_us: u64,
    maximum_us: u64,
}
fn us(t: Duration) -> u64 {
    t.as_micros() as u64
}
fn quantiles(mut values: Vec<u64>) -> Tail {
    values.sort_unstable();
    let at = |p: usize| values[(p * values.len()).div_ceil(100) - 1];
    Tail {
        p50_us: at(50),
        p95_us: at(95),
        p99_us: at(99),
        maximum_us: at(100),
    }
}
#[derive(Debug, Serialize)]
struct Run {
    mode: String,
    interaction: &'static str,
    logical_size: [u32; 2],
    scale: f32,
    simulated_hz: u32,
    count: usize,
    input: Tail,
    layout: Tail,
    tessellation: Tail,
    total: Tail,
    more_than_one_interval: usize,
    max_backlog: usize,
    max_egui_primitives: usize,
    max_texture_updates: usize,
}
fn frame(d: &mut Desk, dt: f64, mut input: impl FnMut(&mut Desk)) -> [u64; 6] {
    let start = Instant::now();
    input(d);
    let routed = Instant::now();
    let (out, _) = d.run(Duration::from_secs_f64(d.now + dt));
    let built = Instant::now();
    let mesh = d.context.tessellate(out.shapes, out.pixels_per_point);
    let n = mesh.len();
    let uploads = out.textures_delta.set.len();
    std::hint::black_box(&mesh);
    drop(mesh);
    drop(out.textures_delta);
    let elapsed = start.elapsed();
    let layout = built - routed;
    let input = routed - start;
    let tess = elapsed.saturating_sub(input + layout);
    d.resources.frame_ms = elapsed.as_secs_f32() * 1000.;
    d.timing.prepared(elapsed, d.refresh, d.paint.busy());
    d.timing.present(start, d.editor.drawing());
    d.requests.clear();
    [
        us(input),
        us(layout),
        us(tess),
        us(elapsed),
        n as u64,
        uploads as u64,
    ]
}
fn run(
    d: &mut Desk,
    hz: u32,
    name: &'static str,
    n: usize,
    mut inject: impl FnMut(&mut Desk, usize),
) -> Run {
    let dt = 1. / f64::from(hz);
    d.event(crate::Event::RefreshHz(hz as f32));
    for _ in 0..10 {
        frame(d, dt, |_| {});
    }
    let mut samples = Vec::with_capacity(n);
    let mut max_backlog = 0;
    for i in 0..n {
        samples.push(frame(d, dt, |d| inject(d, i)));
        max_backlog = max_backlog.max(d.paint.backlog());
    }
    let distribution = |axis: usize| quantiles(samples.iter().map(|s| s[axis]).collect());
    let result = Run {
        mode: format!("{:?}", d.shell.active_layout),
        interaction: name,
        logical_size: d.size.map(|x| (x as f32 / d.ppp).round() as u32),
        scale: d.ppp,
        simulated_hz: hz,
        count: n,
        input: distribution(0),
        layout: distribution(1),
        tessellation: distribution(2),
        total: distribution(3),
        more_than_one_interval: samples
            .iter()
            .filter(|s| s[3] * u64::from(hz) > 1_000_000)
            .count(),
        max_backlog,
        max_egui_primitives: samples.iter().map(|s| s[4] as usize).max().unwrap(),
        max_texture_updates: samples.iter().map(|s| s[5] as usize).max().unwrap(),
    };
    println!(
        "{} {}  {} Hz input  {:?}  max backlog {max_backlog}",
        result.mode, name, hz, result.total
    );
    result
}
fn emit(d: &mut Desk, source: Source, at: Pos2, phase: Phase, offset: u64) {
    let p = at * d.ppp;
    d.event(pointer(
        64,
        source,
        phase,
        p.x,
        p.y,
        (d.now * 1e6) as u64 + offset,
    ));
}
fn board(mode: Mode) -> Desk {
    let tablet = mode != Mode::Desktop;
    let mut d = desk(tablet, if tablet { [2560, 1600] } else { [1664, 940] });
    if tablet {
        d.ppp = 2.;
    }
    let mut doc = Document::new(3840, 2160, Depth::Sixteen).unwrap();
    let width = doc.width;
    for tx in 1..29 {
        for ty in (1..15).step_by(2) {
            for dy in 0..12 {
                let rgba = [tx as u16 * 1700, ty as u16 * 1200, 18602, 59535];
                doc.active_mut()
                    .pixels
                    .row_mut(tx * 128 + 64, ty * 128 + 32 + dy, width)[..48]
                    .fill(rgba);
            }
        }
    }
    d.view = crate::view::View::new(doc.dimensions());
    d.editor = Editor::new(doc);
    d.gpu_enabled = true;
    d.choose_layout(mode);
    d.brush_mut().size = 13.;
    for _ in 0..8 {
        frame(&mut d, 1. / 120., |_| {});
    }
    assert_eq!(d.shell.active_layout, mode);
    d
}

fn draw_path(d:&mut Desk,i:usize,count:usize){
    for j in 0..3 {
        let k=i*3+j;
        let t=k as f32/(3*count-1) as f32;
        let doc=pos2(420.+3000.*t,1080.+445.*(t*23.).sin());
        let at=d.view.screen(doc);
        let phase=if k==0 {Phase::Down} else if k+1==count*3 {Phase::Up} else {Phase::Move};
        emit(d,Source::Pen,at,phase,j as u64*2000);
    }
}
fn touch_palettes(d:&mut Desk,mode:Mode,count:usize)->Run{
    let rev=d.editor.revision();
    let mut viewed=0;
    let frames=run(d,120,"open-scroll-dismiss",count,|d,i|{
        // Open from the real header, scroll the contents, and dismiss by
        // tapping the canvas. Reuse the same pen/finger event boundary.
        let (head,inside)=match mode{
            Mode::Sketch=>(pos2(1110.,26.),pos2(1060.,282.)),
            Mode::Float=>(pos2(148.,35.),pos2(204.,282.)),
            _=>(pos2(141.,28.),pos2(204.,282.)),
        };
        let page=if mode==Mode::Sketch{Page::Draw}else{Page::Actions};
        if d.shell.tray.is(page){viewed+=1;}
        match i%24{
            0=>emit(d,Source::Finger,head,Phase::Down,0),
            1=>emit(d,Source::Finger,head,Phase::Up,0),
            5..=15=>d.event(Event::Scroll{
                x:inside.x*d.ppp,y:inside.y*d.ppp,dx:0.,
                dy:if i%24<10{-42.}else{42.},
            }),
            19=>emit(d,Source::Pen,pos2(629.,370.),Phase::Down,0),
            20=>emit(d,Source::Pen,pos2(629.,370.),Phase::Up,0),
            _=>{}
        }
    });
    assert!(viewed>=count/2,"{mode:?} open on only {viewed} frames");
    assert_eq!(d.editor.revision(),rev);
    assert!(!d.shell.tray.open() && !d.paint.busy() && !d.editor.drawing());
    frames
}

mod large;

#[test]
#[ignore = "synthetic interactive benchmark on a clean release runner"]
fn synthetic_workbench_latency() {
    let mut runs = vec![];
    const N: usize = 240;
    for mode in Mode::ALL {
        let mut d = board(mode);
        let hz = if d.android { 120 } else { 144 };
        let center = d.view.rect.center();
        runs.push(run(&mut d, hz, "hover", N, |d, i| {
            let v = i as f32 / 21.;
            emit(
                d,
                Source::Pen,
                center + vec2(v.sin() * 325., (v * 1.8).cos() * 122.),
                Phase::Hover,
                0,
            );
        }));
        let transform_hz = if d.android { 90 } else { 165 };
        runs.push(run(&mut d, transform_hz, "zoom-rotate", N, |d, i| {
            let anchor = center + vec2(4., 16.);
            let s = if i % 60 < 30 { 1. } else { -1. };
            d.event(Event::Scroll {
                x: anchor.x * d.ppp,
                y: anchor.y * d.ppp,
                dx: 0.,
                dy: s * 7.,
            });
            d.raw.modifiers.alt = true;
            d.event(Event::Scroll {
                x: anchor.x * d.ppp,
                y: anchor.y * d.ppp,
                dx: 0.,
                dy: s,
            });
            d.raw.modifiers.alt = false;
        }));
        d.view.fit();
        if d.android {
            let start = d.shell.hot.unwrap().button.center();
            let rev = d.editor.revision();
            runs.push(run(&mut d, 120, "swatch-drag", N, |d, i| {
                if i == 0 {
                    emit(d, Source::Pen, start, Phase::Down, 0);
                }
                let t = i as f32 / 18.;
                emit(
                    d,
                    Source::Pen,
                    center + vec2(260. * t.sin(), 112. * t.cos()),
                    if i + 1 == N { Phase::Up } else { Phase::Move },
                    4000,
                );
            }));
            assert_eq!(rev, d.editor.revision());
            assert!(d.input.swatch.is_none());
            let start = d.shell.adjust.size_center().expect("brush control");
            let initial = d.brush().size;
            let mut varied = false;
            runs.push(run(&mut d, 120, "diameter", N, |d, i| {
                if i == 0 {
                    emit(d, Source::Finger, start, Phase::Down, 0);
                }
                let p = start + vec2(0., -(i as f32 / 14.).sin() * 52.);
                emit(
                    d,
                    Source::Finger,
                    p,
                    if i + 1 == N { Phase::Up } else { Phase::Move },
                    4000,
                );
                varied |= d.brush().size != initial;
            }));
            assert!(varied && !d.shell.adjust.dragging());
            d.brush_mut().size = initial;
        }
        if d.android {runs.push(touch_palettes(&mut d,mode,N));}
        for (tool,size,opacity,rgb,name) in [
            (Tool::Brush,13.,0.79,[172,39,66],"pen-13px-79pct"),
            (Tool::Brush,13.,1.,[17,59,97],"pen-13px-solid"),
            (Tool::Smudge,74.,1.,[17,59,97],"smudge-74px"),
            (Tool::Eraser,58.,0.62,[17,59,97],"erase-58px-62pct"),
        ]{
            d.select_tool(tool);
            d.color=rgb;
            d.brush_mut().size=size;
            d.brush_mut().opacity=opacity;
            let points=d.timing.points;
            runs.push(run(&mut d,hz,name,N,|d,i|draw_path(d,i,N)));
            d.finish_ink();
            assert_eq!(d.timing.points-points,(N*3) as u64,"{mode:?} {name}");
            assert!(d.editor.can_undo());
        }
        d.select_tool(Tool::Brush);
        d.shell.palette = true;
        d.dock.color_page(373);
        runs.push(run(&mut d, 240, "palette-open", N, |d, i| {
            emit(
                d,
                Source::Mouse,
                center + vec2(36. * (i as f32 * 0.05).cos(), 18.),
                Phase::Hover,
                0,
            );
        }));
        d.shell.palette = false;
        d.gallery.fixture(&d.context, 1, 0);
        runs.push(run(&mut d, 60, "gallery-scroll", N, |d, i| {
            d.event(Event::Scroll {
                x: center.x * d.ppp,
                y: center.y * d.ppp,
                dx: 0.,
                dy: if i % 60 < 30 { -24. } else { 24. },
            });
        }));
    }
    large::workbench(&mut runs, N);
    let report = serde_json::json!({
        "units":"microseconds", "scope":"Simulated in-process input, layout, CPU draw preparation and tessellation only. No GPU execution or display latency.",
        "pacing":"unpaced burst, virtual event intervals", "canvas":[3840,2160,16], "frames":N,
        "runs":runs
    });
    std::fs::write(
        "ui-report.json",
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}
