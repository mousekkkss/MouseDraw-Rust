//! Construct descriptors and one tiny pattern in memory. No external
//! preset, resource lookup or application state is needed by these tests.
use super::*;
use mousedraw_ink::{Contact, DualMode, InputSource, PaperBlend, Sampling};
use std::f32::consts::PI;

type Fields<'a> = &'a [(&'a str, Vec<u8>)];

fn percent(value: f64) -> Vec<u8> {
    tagged("UntF#Prc", value.to_be_bytes().to_vec())
}

fn int(value: i32) -> Vec<u8> {
    tagged("long", value.to_be_bytes().to_vec())
}

fn on() -> Vec<u8> {
    tagged("bool", vec![1])
}

fn object(class: &str, fields: Fields<'_>) -> Vec<u8> {
    tagged("Objc", descriptor(class,fields))
}

fn mode(name: &str) -> Vec<u8> {
    tagged("enum", [keyed("BlnM"), keyed(name)].concat())
}

fn sensor(source: i32, minimum: f64, amount: f64) -> Vec<u8> {
    object("dynamics", &[
        ("bVTy", int(source)), ("Mnm ", percent(minimum)),
        ("jitter", percent(amount)), ("fStp", int(4)),
    ])
}

fn circle(size: f64) -> Vec<u8> {
    object("computedBrush", &[
        ("Dmtr", tagged("UntF#Pxl", size.to_be_bytes().to_vec())),
        ("Spcn", percent(25.)), ("Hrdn", percent(100.)),
    ])
}

fn load(fields: Fields<'_>, extra: Vec<u8>) -> Preset {
    let mut entries = vec![("Nm  ", tagged("TEXT", unicode("合成笔尖"))), ("Brsh", circle(16.))];
    entries.extend_from_slice(fields);
    let list = tagged("VlLs", [long(1), object("preset", &entries)].concat());
    let data = descriptor("null", &[("Brsh", list)]);
    let raw = [word(6), word(1), section("desc", [long(16), data].concat()), extra].concat();
    import("synthetic.abr", &raw).unwrap().remove(0)
}

fn brush(fields: Fields<'_>) -> Brush {
    load(fields, Vec::new()).brush
}

#[test]
fn independent_flow_and_opacity_determine_the_covered_word_in_both_depths() {
    for (flow_min, limit_min, alpha) in [
        (0., 50., 36864), (50., 0., 30720)
    ] {
        let b = brush(&[
            ("useScatter", on()), ("Cnt ", int(2)),
            ("usePaintDynamics", on()),
            ("prVr", sensor(2, flow_min, 0.)), ("opVr", sensor(2, limit_min, 0.)),
        ]);
        assert_eq!(b.contact, Contact::Legacy);
        assert_eq!(b.sampling, Sampling::Native);
        assert!(!b.pressure_opacity && b.dynamics.flow.0.is_empty());
        assert_eq!(b.controls.flow[0].source, InputSource::Pressure);
        assert_eq!(b.controls.opacity[0].source, InputSource::Pressure);
        for sixteen in [false, true] {
            let resolved = b.clone().for_precision(sixteen);
            let mut paper = Field([[[0;4];48];9]);
            let ink = [777, 3333, 58993, 65535];
            let mut live = PreviewSampler::new(resolved.clone(), Tool::Brush, ink, 12, paper.size());
            let mut stroke = Stroke::new(resolved, Tool::Brush, ink, 12);
            let p = InkPoint::new(24.5, 4.5, 0.5, 1000);
            let mut preview = Vec::new();
            live.push_into(p, &mut preview);
            let dabs = stroke.push(p, &mut paper);
            assert_eq!(dabs, preview);
            assert_eq!(dabs.len(), 2);
            let flow = 0.5 + flow_min as f32 / 200.;
            let limit = 0.5 + limit_min as f32 / 200.;
            assert!(dabs.iter().all(|d| d.flow == flow && d.ceiling == limit));
            // Two full overlapping stamps. Flow is integrated as 1-(1-f)^2
            // and the largest opacity multiplies that result only once.
            assert_eq!(paper.0[4][24], [777,3333,58993,alpha]);
        }
    }
}

#[test]
fn tool_units_precedence_and_section_switches_discard_stale_inputs() {
    let stale = brush(&[
        ("prVr", sensor(2, 75., 0.)), ("opVr", sensor(1, 0., 0.)),
        ("szVr", sensor(2, 0., 0.)), ("angleDynamics", sensor(5, 0., 0.)),
        ("scatterDynamics", sensor(2, 0., 80.)), ("Cnt ", int(8)),
        ("overridePosePressure", on()), ("brushPosePressure", percent(5.)),
    ]);
    assert_eq!(stale.controls, Default::default());
    assert_eq!(stale.fixed_pressure, None);
    assert_eq!((stale.count, stale.scatter, stale.follow_initial), (1, 0., false));
    assert!(stale.classic_random && stale.sampling == Sampling::Legacy);
    let b = brush(&[
        ("useTipDynamics", on()), ("minimumDiameter", percent(25.)),
        ("szVr", sensor(3, 80., 0.)), ("usePaintDynamics", on()),
        ("prVr", sensor(2, 75., 0.)), ("opVr", sensor(3, 50., 0.)),
        ("toolOptions", object("PbTl", &[
            ("Opct", int(40)), ("flow", percent(25.)), ("smoothing", on()),
            ("smoothingValue", percent(55.)), ("pressureSmoothing", on()),
            ("prVr", sensor(3, 0., 0.)), ("usePressureOverridesSize", on()),
            ("usePressureOverridesOpacity", on()),
        ])),
    ]);
    assert_eq!((b.opacity, b.flow, b.stabilization, b.pressure_smoothing),
        (0.4, 0.25, 0.55, 0.35));
    assert_eq!(b.controls.size[0].minimum, 0.25);
    assert_eq!(b.controls.size[0].source, InputSource::Pressure);
    assert_eq!(b.controls.flow[0].source, InputSource::Tilt);
    assert_eq!(b.controls.opacity[0].source, InputSource::Pressure);
    let p = InkPoint { tilt_x:b.max_tilt*0.5, ..InkPoint::new(24.5,4.5,0.5,1) };
    let mut paper = Field([[[0;4];48];9]);
    let mut stroke = Stroke::new(b, Tool::Brush, [65535;4], 23);
    let stamp = stroke.push(p, &mut paper)[0];
    assert_eq!((stamp.radius, stamp.flow, stamp.ceiling), (5., 0.125, 0.75));
    let forced = brush(&[("toolOptions",object("PbTl", &[
        ("usePressureOverridesSize",on()), ("usePressureOverridesOpacity",on()),
    ]))]);
    assert_eq!(forced.controls.size[0].source, InputSource::Pressure);
    assert_eq!(forced.controls.opacity[0].source, InputSource::Pressure);
    assert!(forced.controls.flow.is_empty());
}

#[test]
fn four_step_transfer_and_pen_pose_have_distinct_inputs() {
    let b = brush(&[
        ("usePaintDynamics",on()), ("prVr",sensor(1, 25., 0.)),
        ("opVr",sensor(2, 0., 0.)), ("useBrushPose",on()),
        ("overridePosePressure",on()), ("brushPosePressure",percent(75.)),
        ("overridePoseTiltX",on()), ("brushPoseTiltX",int(-35)),
        ("overridePoseAngle",on()), ("brushPoseAngle",int(90)),
        ("useTipDynamics",on()), ("roundnessDynamics",sensor(3, 0., 0.)),
        ("minimumRoundness",percent(50.)),
    ]);
    assert_eq!(b.fade_steps, 4);
    for sixteen in [false,true] {
        let mut paper = Field([[[0;4];48];9]);
        let mut stroke = Stroke::new(b.clone().for_precision(sixteen), Tool::Brush, [65535;4], 3);
        let mut dabs = Vec::new();
        for i in 0..=4 {
            dabs.extend(stroke.push(InkPoint::new(8.5 + 4.*i as f32, 4.5, 0.15, i*4000), &mut paper));
        }
        let flow: Vec<_> = dabs.iter().map(|d|d.flow).collect();
        assert_eq!(flow, [1.,0.8125,0.625,0.4375,0.25]);
        for stamp in dabs {
            assert_eq!((stamp.ceiling,stamp.ratio),(0.75,0.75));
            assert!((stamp.angle - 1.5 * PI).abs() < 1e-6);
        }
    }
}

#[test]
fn a_second_head_can_paint_inside_a_primary_spacing_in_both_depths() {
    // The main circle is 16 px at 25% spacing. The inner circle is 2 px
    // at 100%, so only the second cursor should advance after two pixels.
    let b = brush(&[("dualBrush", object("dual", &[
        ("useDualBrush", on()), ("Brsh", circle(2.)),
        ("Spcn", percent(100.)), ("BlnM", mode("Mltp")),
        ("scatterDynamics",sensor(2, 0., 100.)),
    ]))]);
    assert!(b.independent_dual() && !b.supports_ink6());
    let second = b.dual.as_ref().unwrap().independent.as_ref().unwrap();
    assert_eq!((second.spacing, second.scatter, second.press), (1., 0., false));
    for sixteen in [false, true] {
        let mut field = Field([[[0;4];48];9]);
        let mut pen = Stroke::new(b.clone().for_precision(sixteen), Tool::Brush, [65535;4], 9);
        assert_eq!(pen.push(InkPoint::new(20.5, 4.5, 0.3, 0), &mut field).len(), 1);
        assert_eq!(field.0[4][22][3], 0);
        assert!(pen.push(InkPoint::new(22.5, 4.5, 0.3, 4000), &mut field).is_empty());
        assert_eq!(field.0[4][22][3], 65535);
    }
}

#[test]
fn spread_and_sensor_response_are_not_two_random_scales() {
    let b = brush(&[
        ("useTipDynamics",on()), ("angleDynamics", sensor(6, 0., 25.)),
        ("useScatter",on()), ("Cnt ",int(4)), ("countDynamics",sensor(2, 25., 10.)),
        ("scatterDynamics",sensor(3, 50., 180.)),
        ("dualBrush",object("dual", &[
            ("useDualBrush",on()), ("Brsh",circle(8.)), ("Cnt ",int(3)),
            ("BlnM",mode("Scrn")), ("useScatter",on()), ("bothAxes",on()),
            ("countDynamics",sensor(3, 0., 0.)), ("scatterDynamics",sensor(2, 0., 60.)),
        ])),
        ("useColorDynamics",on()), ("clVr",sensor(2,10.,20.)), ("H   ",percent(50.)),
        ("Brgh",percent(30.)), ("purity",percent(-50.)), ("Strt",percent(45.)),
    ]);
    assert!(b.follow_direction && b.controls.force_direction);
    assert_eq!((b.angle_jitter, b.count, b.scatter, b.scatter_both),(PI*0.25,4,1.8,false));
    assert_eq!(b.controls.count[0].jitter,0.1);
    assert_eq!(b.controls.scatter[0].source,InputSource::Tilt);
    assert_eq!(b.controls.scatter[0].jitter,0.);
    let head = b.dual.as_ref().unwrap();
    assert_eq!(head.mode,DualMode::Screen);
    let second = head.independent.as_ref().unwrap();
    assert_eq!((second.count,second.scatter,second.both),(3,0.6,true));
    assert_eq!(second.amount[0].source,InputSource::Tilt);
    assert_eq!(second.spread[0].source,InputSource::Pressure);
    assert_eq!(second.spread[0].jitter,0.);
    assert_eq!((b.hue_jitter,b.saturation_jitter,b.value_jitter,b.purity),(PI*0.5,0.45,0.3,-0.5));
    assert_eq!((b.background_mix,b.controls.background[0].minimum,b.color_per_tip),(1.,0.1,false));
    let value = serde_json::to_vec(&b).unwrap();
    let back: Brush = serde_json::from_slice(&value).unwrap();
    assert_eq!(b,back.normalized());
}

fn pattern() -> Vec<u8> {
    let area = [long(0),long(0),long(1),long(2)].concat();
    let channel = [long(16),area.clone(),word(16),vec![0],word(123),word(54321)].concat();
    let record = [area,long(1),long(1),block(&channel,false),long(0),long(0)].concat();
    let sheet = [long(1),long(1),word(1),word(2),unicode(""),vec![1,b'x'],
        long(3),block(&record,false)].concat();
    section("patt",block(&sheet,true))
}

#[test]
fn embedded_sheet_keeps_its_original_words_before_inversion_and_pressure() {
    for dynamic in [false,true] {
        let b = load(&[
            ("useTexture",on()), ("Txtr",object("pattern",&[("Idnt",tagged("TEXT",unicode("x")))])),
            ("textureDepth",percent(80.)), ("textureScale",percent(175.)), ("InvT",on()),
            ("textureBlendMode",mode("Ovrl")), ("textureBrightness",int(-25)),
            ("textureContrast",percent(50.)), ("minimumDepth",percent(25.)),
            ("textureDepthDynamics",sensor(if dynamic {2} else {0},0.,0.)),
        ], pattern()).brush;
        assert_eq!(b.texture.as_ref().unwrap().coverage(), &[123,54321]);
        assert_eq!((b.texture_strength,b.texture_scale),(0.8,1.75));
        let recipe = b.controls.paper_recipe.as_ref().unwrap();
        assert_eq!((recipe.after_stroke,recipe.per_tip,recipe.invert),(!dynamic,dynamic,true));
        assert_eq!((recipe.mode,recipe.brightness,recipe.contrast),(PaperBlend::Contrast,-0.25,0.5));
        if dynamic {
            assert_eq!(recipe.depth[0].source,InputSource::Pressure);
            assert_eq!(recipe.depth[0].minimum,0.25);
        }
        let mut field = Field([[[0;4];48];9]);
        let mut stroke = Stroke::new(b.clone(), Tool::Brush, [65535;4], 23);
        let stamp = stroke.push(InkPoint::new(24.5,4.5,0.5,4),&mut field)[0];
        assert_eq!(stamp.texture, if dynamic {0.5} else {0.8});
        assert_eq!(b.texture.as_ref().unwrap().coverage(), &[123,54321]);
    }
}

#[test]
fn mixer_wetness_and_smudge_strength_do_not_duplicate_opacity_or_reduce_charge() {
    let mixer = brush(&[("toolOptions",object("MixB",&[
        ("mix",percent(50.)), ("wetness",int(45)), ("dryness",percent(35.)),
        ("Opct",percent(25.)), ("flow",int(60)),
    ]))]);
    assert_eq!((mixer.wetness, mixer.color_pickup, mixer.dilution, mixer.dryout), (0.,0.5,0.45,0.35));
    assert_eq!((mixer.pigment_load, mixer.wet_alpha, mixer.opacity, mixer.flow),(1.,true,0.25,0.6));
    let smear = brush(&[("toolOptions", object("SmTl", &[
        ("SmdS",on()), ("Prs ",percent(65.)), ("Opct",int(80)),
    ]))]);
    assert_eq!((smear.opacity,smear.smudge_strength,smear.sample_lower),(0.65,0.55,true));
    let unsupported = load(&[
        ("usePaintDynamics",on()), ("prVr",sensor(4, 0., 0.)),
        ("opVr",sensor(7, 40., 10.)), ("useTipDynamics",on()),
        ("angleDynamics",sensor(8,0.,0.)),
    ],Vec::new());
    assert_eq!(unsupported.warnings.len(),1);
    assert!(unsupported.brush.controls.flow.is_empty());
    assert_eq!(unsupported.brush.controls.opacity[0].source,InputSource::Off);
    assert_eq!(unsupported.brush.controls.opacity[0].jitter,0.1);
}

#[test]
fn fixed_image_flip_and_per_dab_random_mirror_use_different_descriptors() {
    let shape = object("sampledBrush", &[
        ("sampledData",tagged("TEXT",unicode("mask"))),
        ("flipX",on()), ("Dmtr",tagged("UntF#Pxl",16f64.to_be_bytes().to_vec())),
    ]);
    let item = object("preset",&[
        ("Nm  ",tagged("TEXT",unicode("合成镜像"))), ("Brsh",shape),
        ("useTipDynamics",on()), ("flipY",on()),
    ]);
    let list = tagged("VlLs",[long(1),item].concat());
    let data = descriptor("null",&[("Brsh",list)]);
    let sample = [vec![4],b"mask".to_vec(),vec![0;10],bitmap()].concat();
    let bytes = [word(6),word(1),section("desc",[long(16),data].concat()),
        section("samp",block(&sample,true))].concat();
    let b = import("local.abr",&bytes).unwrap().remove(0).brush;
    assert_eq!(b.tip.as_ref().unwrap().coverage(), &[65535,2,0]);
    assert_eq!(b.controls.mirror_jitter,[false,true]);
    let raw = json!({"tip":"round","size":16,"pressureSize":false,
        "advanced":{"enabled":true,"shape":{"enabled":true,"jitterY":true}}});
    let legacy = legacy_parameters(&raw).unwrap();
    assert_eq!(legacy.controls.mirror_jitter,b.controls.mirror_jitter);
    let inactive = brush(&[("flipX",on()),("flipY",on())]);
    assert_eq!(inactive.controls.mirror_jitter,[false;2]);
    let mut live = PreviewSampler::new(b.clone(),Tool::Brush,[65535;4],0x5ac2_991c,[48,9]);
    let mut stamps = Vec::new();
    live.push_into(InkPoint::new(24.,4.,1.,0),&mut stamps);
    assert_eq!(stamps[0].mirror,[false,true]);
    assert_eq!(b.tip.as_ref().unwrap().coverage(), &[65535,2,0]);
}

#[test]
fn smudge_defaults_follow_tool_switches_without_replacing_authored_zeroes() {
    for kind in ["PbTl","MixB","SmTl"] {
        let mut preset = load(&[("toolOptions",object(kind,&[
            ("flow",percent(0.)), ("Opct",int(80)), ("Prs ",percent(0.)),
            ("mix",int(0)), ("dryness",percent(0.)), ("wetness",percent(0.)),
        ]))],Vec::new());
        preset.brush.drag = 0.;
        let back: Preset = serde_json::from_slice(&serde_json::to_vec(&preset).unwrap()).unwrap();
        let paint = back.for_tool(Tool::Brush);
        let smear = back.for_tool(Tool::Smudge);
        assert_eq!((paint.drag,paint.flow,paint.color_pickup,paint.dryout,paint.dilution),
            (0.,0.,0.,0.,0.));
        assert_eq!((smear.drag,smear.smudge_strength,smear.smudge_flow()),(0.5,0.55,1.));
        if kind == "SmTl" {
            assert_eq!(smear.opacity,0.);
            assert_eq!(smear.smudge_gain(),0.);
        } else {
            assert_eq!(smear.opacity,0.8);
            assert!((smear.smudge_gain() - 0.3652).abs() < 1e-7);
        }
    }
    let ellipse = [long(0),word(10),word(36),word(50),word(90),word(85)].concat();
    let old = [word(1),word(1),word(1),block(&ellipse,false)].concat();
    let old = import("ellipse.abr",&old).unwrap().remove(0);
    assert_eq!((old.brush.smudge_strength,old.smudge_drag),(0.55,Some(0.5)));
}

#[test]
fn mixer_fixed_paper_uses_material_depth_while_a_tip_keeps_its_own_texture() {
    for per_tip in [false,true] {
        let b = load(&[
            ("toolOptions",object("MixB",&[("mix",int(0)), ("wetness",percent(0.))])),
            ("useTexture",on()), ("Txtr",object("pattern",&[("Idnt",tagged("TEXT",unicode("x")))])),
            ("textureDepth",percent(80.)), ("textureBlendMode",mode("Ovrl")),
            ("TxtC",tagged("bool",vec![u8::from(per_tip)])),
        ],pattern()).brush;
        let recipe = b.controls.paper_recipe.as_ref().unwrap();
        assert_eq!((recipe.after_stroke,recipe.per_tip),(false,per_tip));
        assert_eq!((b.paper_enabled(),b.tip_grain()),(!per_tip,per_tip));
        assert_eq!(b.texture.as_ref().unwrap().coverage(), &[123,54321]);
        for sixteen in [false,true] {
            let mut field = Field([[[0;4];48];9]);
            let mut stroke = Stroke::new(b.clone().for_precision(sixteen),Tool::Brush,[65535;4],17);
            let d = stroke.push(InkPoint::new(24.5,4.5,0.5,0),&mut field)[0];
            let expected = if per_tip { 0.8 } else { 0.8 * (0.08 + 0.56 * 0.5) };
            assert!((d.texture - expected).abs()<1e-6);
        }
    }
}
