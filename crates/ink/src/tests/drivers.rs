use super::*;
use crate::dynamics::{Signals, Streams};

fn driver(source: InputSource) -> Driver {
    Driver { source, ..Driver::default() }
}

fn evaluate(b: &Brush, speed: f32) -> Dab {
    let signals = Signals {
        point: InkPoint {
            tilt_y: b.max_tilt * 0.5,
            ..InkPoint::new(37.5, 22.5, 0.25, 1000)
        },
        continuous: false,
        distance: 25.,
        total: Some(100.),
        speed,
        direction: 0.,
        initial: None,
        spray: false,
    };
    b.evaluate(signals, 12, &mut Streams::new(12), INK).0.dab
}

#[test]
fn roundness_and_near_vertical_offset_use_their_physical_limits() {
    let mut b=Brush{
        size:24., pressure_size:false, ratio:0.04, projection:true,
        contact:Contact::Legacy, ..Brush::default()
    };
    b.controls.roundness=vec![driver(InputSource::Pressure)];
    for high in [false,true] {
        let mut active=b.clone().for_precision(high);
        assert_eq!(evaluate(&active,0.).ratio,0.02);
        active.projection=false;
        active.ratio=0.0125;
        active.controls.roundness.clear();
        assert_eq!(evaluate(&active,0.).ratio,0.0125);
        active.tilt=true;
        active.tilt_offset=1.;
        active.dynamics.tilt_size=Curve(vec![[0.,0.5],[1.,0.5]]);
        // A constant 67.5% increase in diameter adds 8.1 px on the
        // tilted side of this 24-pixel head. The guard uses degrees.
        for (degrees,delta) in [(0_f32,0.),(0.0005,4.05),(0.01,8.1),(-0.01,-8.1)] {
            let mut grid=Grid::blank(5);
            let mut stroke=Stroke::new(active.clone(),Tool::Brush,INK,1);
            let p=InkPoint {tilt_x:degrees.to_radians(),..point(32.5,20.5)};
            let dab=stroke.push(p,&mut grid)[0];
            assert!((dab.x-32.5-delta).abs()<1e-5,"tilt {degrees}°");
            assert_eq!(dab.y,20.5);
        }
    }
}

#[test]
fn main_input_replaces_pressure_and_extras_only_multiply_that_channel() {
    let mut b = Brush {
        size: 40.,
        minimum_size: 0.9,
        pressure_opacity: true,
        flow: 0.8,
        tilt: false,
        ..Brush::default()
    };
    b.controls.size = vec![
        Driver { minimum: 0.2, ..driver(InputSource::Tilt) },
        Driver { invert: true, ..driver(InputSource::Pressure) },
        Driver { minimum: 0.2, ..driver(InputSource::Speed) },
    ];
    b.controls.flow = vec![
        Driver { invert: true, ..driver(InputSource::Speed) },
        driver(InputSource::Pressure),
    ];
    b.controls.opacity = vec![
        Driver { minimum: 0.2, ..driver(InputSource::Pressure) },
        driver(InputSource::Progress),
    ];
    // The legacy tilt-dependent side and flow are off. An explicit tilt
    // controller still receives the device sensor.
    b.dynamics.tilt_flow = Curve(vec![[0., 0.1], [1., 0.1]]);
    let b = b.normalized();
    let dab = evaluate(&b, 0.25);
    // radius = 20 * .6 * .75 * .4, flow = .8 * .75 * .25, cap = .4 * .25.
    assert!((dab.radius - 3.6).abs() < 1e-5);
    assert!((dab.flow - 0.15).abs() < 1e-6);
    assert!((dab.ceiling - 0.1).abs() < 1e-6);
    assert_eq!(dab.ratio, 1.);
    assert!(b.needs_length());
    let stored = serde_json::to_vec(&b).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&stored).unwrap(), b);
}

#[test]
fn inactive_primary_with_an_extra_signal_retains_basic_pressure() {
    let mut b = Brush {
        size: 20.,
        minimum_size: 0.2,
        pressure_opacity: true,
        ..Brush::default()
    };
    let terms = vec![Driver::default(), driver(InputSource::Speed)];
    b.controls.size = terms.clone();
    b.controls.flow = terms.clone();
    let b = b.normalized();
    assert_eq!(b.controls.flow, terms);
    assert_eq!(b.controls.size, terms);
    let dab = evaluate(&b, 0.5);
    assert!((dab.radius - 2.).abs() < 1e-6);
    assert!((dab.flow - 0.125).abs() < 1e-6);
    assert_eq!(dab.ceiling, 1.);
}

#[test]
fn pre_driver_json_uses_the_same_pressure_and_existing_controls() {
    let text = r#"{"size":20,"pressure_opacity":true,"minimum_size":0.2,
        "controls":{"roundness":[{"source":"Pressure","minimum":0.2}]}}"#;
    let b = serde_json::from_str::<Brush>(text).unwrap().normalized();
    assert!(b.controls.size.is_empty());
    assert!(b.controls.flow.is_empty());
    assert!(b.controls.opacity.is_empty());
    let dab = evaluate(&b, 0.5);
    assert!((dab.radius - 4.).abs() < 1e-6);
    assert!((dab.ratio - 0.4).abs() < 1e-6);
    assert_eq!(dab.flow, 0.25);
    assert_eq!(dab.ceiling, 1.);
}

fn ceiling_pen() -> Brush {
    Brush {
        size: 20.,
        pressure_size: false,
        hardness: 1.,
        spacing: 0.125,
        flow: 0.5,
        controls: Controls {
            opacity: vec![driver(InputSource::Pressure)],
            ..Controls::default()
        },
        ..Brush::default()
    }
}

#[test]
fn covered_words_are_accumulated_flow_times_the_highest_local_ceiling() {
    for tool in [Tool::Brush, Tool::Eraser] {
        let mut grid = Grid::blank(7);
        if tool == Tool::Eraser {
            grid.pixels.fill(INK);
        }
        let b = ceiling_pen();
        let mut pen = Stroke::new(b.clone(), tool, INK, 15);
        let mut preview = PreviewSampler::new(b, tool, INK, 15, grid.size());
        let mut live = Vec::new();
        // Accumulated A16 flow after each dab is 32768, 49152, 57344.
        // Maximum opacity word is 16384, 49151, 49151 respectively.
        for (i, (pressure, weight)) in [(0.25, 8192), (0.75, 36864), (0.125, 43008)].into_iter().enumerate() {
            let p = InkPoint::new(30.5 + 2.5 * i as f32, 20.5, pressure, 4000 * i as u64);
            let dabs = pen.push(p, &mut grid);
            live.clear();
            preview.push_into(p, &mut live);
            assert_eq!(live, dabs);
            assert_eq!(dabs.len(), 1);
            assert_eq!(dabs[0].ceiling, pressure);
            let expected = if tool == Tool::Brush { weight } else { u16::MAX - weight };
            assert_eq!(grid.at(32, 20)[3], expected);
        }
    }
}

#[test]
fn saturated_ink_may_raise_its_peak_after_a_zero_opacity_first_contact() {
    let mut b = ceiling_pen();
    b.flow = 1.;
    let mut grid = Grid::blank(3);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 3);
    pen.push(InkPoint::new(30.5, 20.5, 0., 0), &mut grid);
    assert_eq!(grid.writes, 0);
    pen.push(InkPoint::new(33., 20.5, 0.75, 8000), &mut grid);
    assert_eq!(grid.at(32, 20)[3], 49151);
    pen.finish_at(InkPoint::new(35.5, 20.5, 0.25, 16000), &mut grid);
    assert_eq!(grid.at(32, 20)[3], 49151);
}

#[test]
fn continuous_size_fade_is_measured_in_physical_spacings() {
    let mut b = Brush {
        size: 20.,
        spacing: 0.1,
        pressure_size: false,
        stabilization: 0.,
        fade_steps: 10,
        ..Brush::studio_default(Tool::Brush)
    };
    b.controls.size = vec![driver(InputSource::Fade)];
    assert!(b.continuous(Tool::Brush));
    for count in [1, 4, 16] {
        let mut line = PreviewSampler::new(b.clone(), Tool::Brush, INK, 9, [W as u32, H as u32]);
        let mut dabs = vec![];
        for i in 0..=count {
            line.push_into(point(10.5 + 8. * i as f32 / count as f32, 20.5), &mut dabs);
        }
        assert_eq!(dabs[0].radius, 10.);
        assert!((dabs.last().unwrap().radius - 6.).abs() < 1e-5);
    }
}

#[test]
fn tail_rollback_restores_both_accumulation_and_peak_pages() {
    let mut b = ceiling_pen();
    b.taper_end = 27.;
    b.taper_flow = 0.12;
    b.controls.opacity[0].jitter = 0.35;
    let points: Vec<_> = (0..14)
        .map(|i| InkPoint::new(if i % 2 == 0 { 10.5 } else { 70.5 }, 20.5, 0.23 + i as f32 * 0.05, i * 9000))
        .collect();
    let mut cached = Grid::blank(2);
    let mut full = Grid::blank(W);
    run(&mut cached, Tool::Brush, b.clone(), &points);
    // This constant profile forces a full rewind instead of a tail checkpoint.
    b.dynamics.stroke_flow = Curve(vec![[0., 1.], [1., 1.]]);
    let mut reference = Stroke::new(b, Tool::Brush, INK, 17).scalar_reference();
    for p in points { reference.push(p, &mut full); }
    reference.finish(&mut full);
    assert_eq!(cached.pixels, full.pixels);
}
