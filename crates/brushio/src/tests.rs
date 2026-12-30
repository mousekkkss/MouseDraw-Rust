use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgba};
use mousedraw_ink::{Color, InkPoint, PreviewLiquid, PreviewSampler, Stroke, Surface};
use serde_json::json;
use std::io::{Cursor, Write};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

mod abr_transfer;
mod inactive;
mod prbr;

#[test]
fn desktop_pigment_modes_keep_explicit_zero_and_yield_to_the_toolbar() {
    use mousedraw_ink::{blend::Blend,PaintMode};
    let mut raw = json!({"tip":"round","painter":{"version":1,"enabled":true}});
    for &mode in &Blend::ALL[2..] {
        raw["painter"]["pigment"] = json!(mode.code());
        for amount in [0.,0.35,1.] {
            raw["painter"]["blendIntensity"] = json!(amount);
            let mut b = legacy_parameters(&raw).unwrap();
            let p = b.controls.pigment.unwrap();
            assert_eq!((p.mode,p.strength),(mode,amount));
            assert_eq!(b.ink_mode(),if amount == 0. { PaintMode::default() } else { PaintMode::Color(mode) });
            b.paint_mode = PaintMode::Behind;
            assert_eq!(b.ink_mode(),PaintMode::Behind);
            assert_eq!(b.pigment_strength(),1.);
            assert!(b.for_precision(true).controls.pigment.is_none());
        }
    }
    for bad in ["dissolve","unknown"] {
        raw["painter"]["pigment"] = json!(bad);
        assert!(legacy_parameters(&raw).is_err());
    }
    raw["painter"]["pigment"] = json!("multiply");
    raw["painter"]["enabled"] = json!(false);
    assert!(legacy_parameters(&raw).unwrap().controls.pigment.is_none());
}

#[test]
fn numeric_import_modes_offer_a_manual_suggestion_without_changing_the_stroke() {
    use mousedraw_ink::{blend::Blend,PaintMode};
    for (id,expected) in [(2,Some(Blend::Multiply)),(3,Some(Blend::ColorBurn)),(91,None)] {
        let mut raw = parameters();
        raw["stroke-properties"]["blendmode"] = json!(id);
        raw["stroke-properties"]["blendmode-intensity"] = json!(0.42);
        let bytes = zip(&[("properties.json",raw.to_string().as_bytes())]);
        let imported = import("generated.prbr",&bytes).unwrap().remove(0).brush;
        let old = legacy_parameters(&json!({"tip":"round","inputMethod":id,
            "painter":{"enabled":true,"version":1,"blendIntensity":0.42}})).unwrap();
        for b in [imported,old] {
            let p = b.controls.pigment.unwrap();
            assert_eq!((p.mode,p.strength,p.suggestion),(Blend::Normal,0.42,expected));
            assert_eq!(b.ink_mode(),PaintMode::default());
            assert!(b.for_precision(true).controls.pigment.is_none());
        }
    }
}

#[test]
fn desktop_advanced_wetness_with_no_painter_uses_contact_pickup_only_for_live_sections() {
    let mut raw = json!({"tip":"round","wet":0.5,"size":14,"smoothing":0,
        "advanced":{"enabled":true,"color":{"enabled":true,"hue":34}}});
    for painter in [None,Some(false),Some(true)] {
        if let Some(enabled) = painter {
            raw["painter"] = json!({"enabled":enabled,"version":1});
        }
        for advanced in [true,false] {
            raw["advanced"]["color"]["enabled"] = json!(advanced);
            let preset = legacy_parameters(&raw).unwrap();
            let expected = advanced && painter!=Some(true);
            assert_eq!(preset.controls.contact_wash,expected);
            for high in [false,true] {
                let resolved = preset.clone().for_precision(high);
                assert_eq!(resolved.contact_wash(),expected);
                if advanced {
                    assert_eq!(resolved.sampling,mousedraw_ink::Sampling::Native);
                    assert_eq!(resolved.supports_ink6(),!expected);
                }
            }
        }
    }
    raw["painter"]["enabled"] = json!(false);
    raw["advanced"]["color"]["enabled"] = json!(true);
    raw["wet"] = json!(0);
    assert!(!legacy_parameters(&raw).unwrap().controls.contact_wash);
}

#[test]
fn desktop_colour_controls_keep_painter_rolls_even_with_explicit_zeroes() {
    let mut raw = json!({
        "name":"Colour rolls","tip":"round","pressureSize":false,
        "painter":{"enabled":true,"version":1,"saturation":0.16,"value":0.31},
        "advanced":{"enabled":true,"color":{"enabled":true,"perTip":false,
            "saturation":0.17,"brightness":0.09}}
    });
    let pair = |b:&Brush| [b.saturation_jitter,b.value_jitter];
    let b = legacy_parameters(&raw).unwrap();
    assert_eq!(pair(&b),[0.17,0.09]);
    assert_eq!(b.controls.pigment_jitter,[0.16,0.31]);
    assert!(!b.color_per_tip);
    assert!(!b.classic_random);
    assert!(!b.supports_ink6());
    let stored = serde_json::to_vec(&b).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&stored).unwrap(),b);
    raw["advanced"]["color"]["saturation"] = json!(0);
    raw["advanced"]["color"].as_object_mut().unwrap().remove("brightness");
    let zero = legacy_parameters(&raw).unwrap();
    assert_eq!(pair(&zero),[0.;2]);
    assert_eq!(zero.controls.pigment_jitter,[0.16,0.31]);
    raw["advanced"]["color"]["enabled"] = json!(false);
    let solo = legacy_parameters(&raw).unwrap();
    assert_eq!(pair(&solo),[0.16,0.31]);
    assert_eq!(solo.controls.pigment_jitter,[0.;2]);
    raw["painter"]["enabled"] = json!(false);
    raw["advanced"]["color"]["enabled"] = json!(true);
    raw["advanced"]["color"]["brightness"] = json!(0.25);
    let advanced = legacy_parameters(&raw).unwrap();
    assert_eq!(pair(&advanced),[0.,0.25]);
    assert_eq!(advanced.controls.pigment_jitter,[0.;2]);
    assert!(advanced.supports_ink6());
}

pub(super) fn zip(items: &[(&str, &[u8])]) -> Vec<u8> {
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for &(name, body) in items {
        output.start_file(name, options).unwrap();
        output.write_all(body).unwrap();
    }
    output.finish().unwrap().into_inner()
}

pub(super) fn alpha_image(values: &[u16]) -> Vec<u8> {
    let buffer = ImageBuffer::from_fn(values.len() as u32, 1, |x, _| {
        Rgba([0, 0, 0, values[x as usize]])
    });
    let mut stream = Cursor::new(Vec::new());
    DynamicImage::ImageRgba16(buffer)
        .write_to(&mut stream, ImageFormat::Png)
        .unwrap();
    stream.into_inner()
}

fn parameters() -> serde_json::Value {
    json!({
        "display-name": "合成轮廓",
        "head-properties": { "flow": 0.7, "softness": 0.25, "spacing": 0.125, "angle": 1.1 },
        "source-properties": {},
        "stroke-properties": {
            "size-maximum": 0.5, "paint-size": 25, "erase-size": 50, "erase-opacity": 0.4,
            "blend-size": 12.5, "has-size-profile": true, "size-profile": [0,1,0.4,0,1,1]
        },
        "dynamics-properties": { "pressure - effects size": true, "pressure profile - size": [0,1,0.5,0.3,1,0] },
        "blend-properties": { "flow": 0.25, "mix-in": 0.61, "mix-wet": true },
        "jitter-properties": { "angle": 0.5 }
    })
}

struct Field([[Color; 48]; 9]);

impl Surface for Field {
    fn size(&self) -> [u32; 2] {
        [48, 9]
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        &self.0[y as usize][x as usize..]
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        &mut self.0[y as usize][x as usize..]
    }
}

#[test]
fn prbr_zero_wet_pull_keeps_default_smudge_across_word_and_byte_sources() {
    let raw = json!({
        "display-name": "合成双色笔", "head-properties": {"softness":0.5,"spacing":0.03125},
        "dynamics-properties": {}, "source-properties": {},
        "stroke-properties": {"size-maximum":1.25, "blend-size":2.5},
        "blend-properties": {"smudge-amount":0.0, "strength":0.75}
    });
    let data = zip(&[("properties.json", &serde_json::to_vec(&raw).unwrap())]);
    let preset = import("pull.prbr", &data).unwrap().remove(0);
    let paint = preset.for_tool(Tool::Brush);
    assert!(paint.dual.is_none());
    assert_eq!((paint.drag, paint.pickup_blur), (0., 0.75));
    for (sixteen, left, right, moved) in [
        (true, [100, 2001, 30003, 65535], [20100, 42001, 10003, 65535], [10970, 23741, 19133, 65535]),
        (false, [257, 514, 51657, 65535], [51657, 51914, 257, 65535], [28193, 28450, 23721, 65535]),
    ] {
        let mut field = Field([[right; 48]; 9]);
        for row in &mut field.0 {
            row[..24].fill(left);
        }
        let b = preset.for_tool(Tool::Smudge).for_precision(sixteen);
        assert_eq!((b.size, b.drag, b.smudge_strength, b.smudge_blur), (32., 0.5, 0.55, 0.));
        let mut stroke = Stroke::new(b, Tool::Smudge, [65535; 4], 12);
        stroke.push(InkPoint::new(23.5, 4.5, 1., 1), &mut field);
        assert_eq!(field.0[4][24], right);
        let dabs = stroke.finish_at(InkPoint::new(26.5, 4.5, 1., 8001), &mut field);
        assert_eq!(dabs.last().unwrap().pickup.unwrap().source, [-3., 0.]);
        // Exactly one full mask, with transport 0.55 * 0.83 = 0.4565.
        // The byte source uses multiples of 257, ink still writes RGBA16.
        assert_eq!(field.0[4][24..27], [moved; 3]);
        assert_eq!(field.0[4][27], right);
    }
}

#[test]
fn bleed_and_dilution_mix_once_across_opaque_transparent_and_new_pigment() {
    let raw = json!({
        "display-name":"合成取色", "source-properties":{}, "dynamics-properties":{},
        "stroke-properties":{"size-maximum":0.125,"paint-size":6.25},
        "head-properties":{"spacing":1},
        "bleed-properties":{"bleed-mix":0.5},
        "blend-properties":{"mix-in dilution":0.25,"smudge-amount":1,"strength":0}
    });
    let origin = import("paint.json", &serde_json::to_vec(&raw).unwrap()).unwrap().remove(0);
    let old = legacy_parameters(&json!({
        "tip":"water", "size":8,"spacing":1,"smoothing":0,"pressureSize":false,"wet":0.125,
        "painter":{"enabled":true,"bleedMix":0.375,"dilution":0.25,"pull":1,"blur":0}
    })).unwrap();
    for template in [origin.for_tool(Tool::Brush), old] {
        assert_eq!((template.size, template.wetness, template.dilution), (8., 0.5, 0.25));
        let coverage = if template.has_procedural() {
            // The wet pickup still has full chroma. At the centre of an
            // eight-pixel water head its byte source reduces to four
            // neighbours of level 3 before the final pigment composite.
            let mut ready = template.clone();
            ready.prepare_procedural();
            let (w,h,mask,_)=ready.tip.as_ref().unwrap().mip(3);
            assert_eq!((w,h),(8,8));
            let sample = |i: usize| f32::from(mask[i]) * (1. / 65535.);
            let top = sample(27) + (sample(28) - sample(27)) * 0.5;
            let bottom = sample(35) + (sample(36) - sample(35)) * 0.5;
            let amount = ((top + (bottom - top) * 0.5) * 65535. + 0.5) as u16;
            assert!((31000..64000).contains(&amount));
            amount
        } else { u16::MAX };
        for high in [false, true] {
            let brush = template.clone().for_precision(high);
            let ink = [25700, 2570, 53970, 65535];
            let mut before = [[0; 4]; 48];
            before[8] = if high { [46003, 43611, 12927, 65535] } else { [46260, 43690, 12850, 65535] };
            before[16] = [0, 65535, 0, 0];
            before[24] = if high { [1031, 511, 64511, 65535] } else { [1028, 514, 64507, 65535] };
            let mut field = Field([before; 9]);
            let mut pen = Stroke::new(brush.clone(), Tool::Brush, ink, 9);
            let mut preview = PreviewSampler::new(brush.clone(), Tool::Brush, ink, 9, field.size());
            let mut wash = PreviewLiquid::new();
            let mut live = Vec::new();
            // One diameter per step with pull = 1. Opaque then transparent
            // leaves e^(-1/1.7) of the first uptake. The next opaque pixel
            // restores all but exp * (1-exp) of the carried coverage.
            let keep = (-1.0_f64 / 1.7).exp();
            for (index, x) in [8_usize, 16, 24].into_iter().enumerate() {
                let p = InkPoint::new(x as f32 + 0.5, 4.5, 1., 1 + index as u64 * 8000);
                pen.push(p, &mut field);
                preview.push_into(p, &mut live);
                assert_eq!(live.len(), index + 1);
                let shown = wash.mix(&brush, live[index], |u, _| before[u as usize], field.size());
                let mut expected = ink;
                for channel in 0..3 {
                    let first = f64::from(before[8][channel]);
                    let last = f64::from(before[24][channel]);
                    let base = f64::from(ink[channel]);
                    let (color, alpha) = match index {
                        0 => (first, 1.),
                        1 => (first, keep),
                        _ => (keep * first + (1. - keep) * last, 1. - keep * (1. - keep)),
                    };
                    expected[channel] = (base + (color - base) * (0.625 * alpha)).round() as u16;
                }
                assert_eq!(shown.color, expected);
                if before[x][3] == 0 {
                    expected[3] = coverage;
                } else {
                    for (dst, original) in expected[..3].iter_mut().zip(before[x]) {
                        let mix = u32::from(*dst) * u32::from(coverage)
                            + u32::from(original) * u32::from(65535 - coverage);
                        *dst = ((mix + 32767) / 65535) as u16;
                    }
                }
                assert_eq!(field.0[4][x], expected);
            }
            let up = InkPoint::new(24.5, 4.5, 1., 24001);
            assert!(pen.finish_at(up, &mut field).is_empty());
        }
    }
}

#[test]
fn bleed_alone_enables_pickup_and_respects_the_painter_toggle() {
    let read = |wet: f32, enabled: bool| {
        legacy_parameters(&json!({"tip":"water", "wet":wet,
            "painter":{"enabled":enabled,"bleedMix":0.625}})).unwrap()
    };
    let plain = read(0., false);
    assert!(!plain.uses_liquid());
    let tinted = read(0., true);
    assert!(tinted.uses_liquid());
    assert_eq!(tinted.wetness, 0.625);
    assert_eq!(read(0.875, true).wetness, 1.);
}

#[test]
fn painter_pull_and_smear_controls_survive_edits_copies_and_native_round_trip() {
    let raw = json!({
        "name":"合成双工具", "tip":"round", "painter":{"enabled":true, "pull":0.875, "blur":0.125},
        "smear":{"pull":0.25, "flow":0.5, "blur":0.75, "lower":true}
    });
    let source = import("tools.json", &serde_json::to_vec(&raw).unwrap()).unwrap().remove(0);
    let paint = source.for_tool(Tool::Brush);
    let smear = source.for_tool(Tool::Smudge);
    assert_eq!(legacy_parameters(&raw).unwrap(), paint);
    assert_eq!((paint.drag, paint.pickup_blur), (0.875, 0.125));
    assert_eq!((smear.drag, smear.smudge_strength, smear.smudge_blur), (0.25, 0.55, 0.75));
    assert_eq!((smear.smudge_flow(),smear.smudge_strength * smear.smudge_flow()),(0.5,0.275));
    assert!(smear.sample_lower);
    for (tool, drag, wet, pull) in [
        (Tool::Brush, 0.375, 0.375, 0.25),
        (Tool::Smudge, 0., 0.875, 0.),
    ] {
        let mut edited = source.for_tool(tool);
        edited.drag = drag;
        let mut copy = Preset::new("合成副本", edited);
        copy.inherit_drag(&source, tool);
        let saved = serde_json::to_vec(&copy).unwrap();
        let restored: Preset = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.for_tool(Tool::Brush).drag, wet);
        assert_eq!(restored.for_tool(Tool::Smudge).drag, pull);
        let restored = restored.for_tool(Tool::Smudge);
        assert_eq!((restored.smudge_strength, restored.smudge_flow()), (0.55, 0.5));
        assert_eq!(restored.smudge_strength * restored.smudge_flow(), 0.275);
    }
    let native = Preset::new("原生", paint);
    let old = serde_json::to_value(&native).unwrap();
    assert!(old.get("smudge_drag").is_none());
    let restored: Preset = serde_json::from_value(old).unwrap();
    assert_eq!(restored.for_tool(Tool::Smudge).drag, 0.875);
}

#[test]
fn omitted_legacy_fields_inherit_the_g_pen_but_explicit_zeroes_survive() {
    let raw = json!({"name":"合成省略字段","tip":"round"});
    let bytes = serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":raw})).unwrap();
    let imported = import("sparse.mdbrush",&bytes).unwrap().remove(0).for_tool(Tool::Brush);
    assert_eq!(imported, legacy_parameters(&raw).unwrap());
    assert_eq!((imported.size, imported.spacing, imported.minimum_size, imported.stabilization),
        (14., 0.085, 0.06, 0.32));
    assert!(imported.pressure_size && !imported.pressure_opacity);
    let explicit = legacy_parameters(&json!({"tip":"round","size":19,"spacing":0.03,
        "minSize":0,"smoothing":0,"pressureSize":false})).unwrap();
    assert_eq!((explicit.size,explicit.spacing,explicit.minimum_size,explicit.stabilization),
        (19.,0.03,0.,0.));
    assert!(!explicit.pressure_size);
}

#[test]
fn disabled_legacy_curves_are_editable_without_enabling_them_during_import_or_replay() {
    let raw=json!({"name":"合成压力","tip":"round","size":24,"pressureSize":false,
        "pressureOpacity":false,"dynamics":{"size":[0,1,0.5,0.75,1,0],"flow":[0,1,0.5,0.25,1,0]}});
    let bytes=serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":raw})).unwrap();
    let preset=import("legacy.mdbrush",&bytes).unwrap().remove(0);
    let active=preset.for_tool(Tool::Brush);
    assert!(!active.pressure_size && !active.pressure_opacity);
    assert_eq!(active,legacy_parameters(&raw).unwrap());
    assert!(active.dynamics.size.0.is_empty() && active.dynamics.flow.0.is_empty());
    let encoded=serde_json::to_vec(&preset).unwrap();
    let again:Preset=serde_json::from_slice(&encoded).unwrap();
    let saved=again.inactive_pressure.unwrap();
    assert_eq!(saved.size.sample(0.5),0.25);
    assert_eq!(saved.flow.sample(0.5),0.75);
}

#[test]
fn action_parameters_match_a_procedural_preset_and_never_decode_images() {
    let raw = json!({"name":"合成动作","size":18,"tip":"square","flow":0.84,
        "advanced":{"enabled":true,
            "inputs":{"enabled":true,"low":0.1,"high":0.93,"pressureSmooth":0.12},
            "transfer":{"enabled":true,"opacity":{"source":"pressure","minimum":0.12,
                "extra":[{"source":"tilt","minimum":0.5}]}},
            "dual":{"enabled":true,"tip":"flat","size":0.63}}});
    let data=serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":raw})).unwrap();
    let preset=import("synthetic.mdbrush",&data).unwrap().remove(0);
    let mut no_label=raw.clone();
    no_label.as_object_mut().unwrap().remove("name");
    let brush=legacy_parameters(&no_label).unwrap();
    assert_eq!(brush,preset.for_tool(Tool::Brush));
    assert_eq!(brush.controls.opacity.len(),2);
    assert!(brush.dual.as_ref().unwrap().tip.is_none());
    for item in [
        json!({"tip":" sample "}), json!({"paper":"sample"}), json!({"tip":"unsupported"}),
        json!({"tip":"ring","sample":"unresolved"}),
        json!({"tip":"leaf","advanced":{"enabled":true,"dual":{"enabled":true,"tip":"invalid"}}}),
        json!({"tip":"star","advanced":{"dual":{"tip":"leaf","url":"external"}}}),
        json!({"advanced":{"dual":{"enabled":false,"tip":"sample"}}}),
        json!({"sequence":{"enabled":false,"images":["fake"]}}),
        json!({"sample":"fake"}), json!({"dualSample":"fake"}), json!({"paperSample":"fake"}),
        json!({"path":"synthetic.png"}), json!({"ribbon":{"enabled":true}}),
    ] {
        assert!(!parameter_only(&item));
        assert!(legacy_parameters(&item).is_err());
    }
}

#[test]
fn dormant_painter_uses_classic_8_and_professional_16_for_basic_deposits() {
    use mousedraw_ink::{Contact,Sampling};
    for opacity in [1.,0.79] {
        for flow in [1.,0.041] {
            for grain in [false,true] {
                let tip=if grain {"grain"} else {"round"};
                let raw=json!({"name":"合成开关","tip":tip,"opacity":opacity,"flow":flow,
                    "scatter":if grain {0.32} else {0.},"count":if grain {3} else {1},
                    "painter":{"version":1,"enabled":true,"deposit":"build"}});
                let brush=legacy_parameters(&raw).unwrap();
                assert_eq!(brush.sampling,Sampling::LegacyPainter);
                assert_eq!(brush.shape==mousedraw_ink::Program::Grain.shape(),grain);
                assert_eq!(brush.grain, 0., "head grain must not be applied as a paper grain");
                let bytes=serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":raw})).unwrap();
                let preset=import("idle.mdbrush",&bytes).unwrap().remove(0);
                assert_eq!(preset.for_tool(Tool::Brush),brush);
                for classic_random in [false,true] {
                    for (high,sampling,contact) in [(false,Sampling::Classic,Contact::Standard),
                                                    (true,Sampling::Native,Contact::Fine)] {
                        let mut b:Brush=serde_json::from_slice(&serde_json::to_vec(&brush).unwrap()).unwrap();
                        assert_eq!(b.controls.match_sampler_random, grain);
                        if grain {
                            assert_eq!(b.clone().for_precision(high).classic_random, !high);
                        }
                        b.set_classic_random(classic_random);
                        assert!(!b.controls.match_sampler_random);
                        let b=b.for_precision(high);
                        assert_eq!((b.sampling,b.contact,b.classic_random),(sampling,contact,classic_random));
                        assert_eq!(b.clone().for_precision(!high),b);
                    }
                }
            }
        }
    }
}

#[test]
fn an_active_depth_driver_anchors_texture_and_does_not_replace_the_head() {
    use mousedraw_ink::{InputSource,PaperKind};
    for explicit in [true,false] {
        let raw = json!({
            "tip":"square","paper":"graphite","paperStrength":0.72,"paperStretch":1.6,
            "painter":{"enabled":true,"mapping":"rotate","profile":[0,0.8,1,0.3]},
            "advanced":{"enabled":true,
                "shape":{"enabled":true,"flipX":true},
                "texture":{"enabled":true,"perTip":explicit,"depth":{
                    "source":"pressure", "extra":[{"source":"tilt","invert":true},
                    {"source":"speed","minimum":0.27},{"source":"progress"}]
                }}
            }
        });
        let b = legacy_parameters(&raw).unwrap();
        assert!(b.tip_grain() && b.has_head_profile() && !b.paper_enabled() && !b.moving_paper());
        assert_eq!(b.texture_strength,0.72);
        let r = b.controls.paper_recipe.unwrap();
        assert_eq!(r.source,Some(PaperKind::Graphite));
        assert!(r.per_tip && r.flip_x && !r.flip_y);
        assert_eq!(r.stretch,1.6);
        assert_eq!(r.depth.len(),3);
        assert_eq!((r.depth[0].source,r.depth[0].minimum),(InputSource::Pressure,0.08));
        assert!(r.depth[1].invert && r.depth[1].source==InputSource::Tilt);
        assert_eq!((r.depth[2].source,r.depth[2].minimum),(InputSource::Speed,0.27));
    }
}

#[test]
fn noise_requires_an_active_texture_section_and_reduces_the_real_contact() {
    use mousedraw_ink::{Color,InkPoint,Sampling,Stroke,Surface};
    struct Sheet([[Color;7];7]);
    impl Surface for Sheet {
        fn size(&self)->[u32;2] {[7,7]}
        fn row(&self,x:u32,y:u32)->&[Color] {&self.0[y as usize][x as usize..]}
        fn row_mut(&mut self,x:u32,y:u32)->&mut [Color] {&mut self.0[y as usize][x as usize..]}
    }
    for high in [false,true] {
        for outer in [false,true] {
            for enabled in [false,true] {
                let b=legacy_parameters(&json!({"size":18,"tip":"round","opacity":0.79,"flow":0.041,
                    "pressureSize":false,"painter":{"version":1,"enabled":true},
                    "advanced":{"enabled":outer,"texture":{"enabled":enabled,"noise":0.8}}})).unwrap()
                    .for_precision(high);
                let noisy=outer&&enabled;
                assert_eq!(b.grain,0.);
                assert_eq!(b.tip_grain(),noisy);
                assert_eq!(b.controls.paper_recipe.as_ref().map(|p|(p.source,p.noise)),
                    noisy.then_some((Some(mousedraw_ink::PaperKind::TipNoise),0.8)));
                assert_eq!(b.sampling,if noisy||high {Sampling::Native} else {Sampling::Classic});
                let mut sheet=Sheet([[[0;4];7];7]);
                let mut stroke=Stroke::new(b,Tool::Brush,[101,1234,60000,65535],61);
                let point=InkPoint::new(3.5,3.5,1.,1);
                stroke.push(point,&mut sheet);
                stroke.finish_at(point,&mut sheet);
                let alpha=sheet.0.iter().flatten().map(|color|color[3]);
                let lo=alpha.clone().min().unwrap();
                let hi=alpha.max().unwrap();
                assert!(lo>0 && hi<=2125);
                if noisy {assert!(lo<hi);} else {assert!(lo==hi && hi>=2121);}
            }
        }
    }
}

#[test]
fn procedural_heads_have_independent_controls_and_no_implicit_spray_or_wetness() {
    use mousedraw_ink::{Program, TipShape};
    for (kind, model) in [
        ("grain",Program::Grain), ("chalk",Program::Chalk), ("pastel",Program::Pastel),
        ("flat",Program::Flat), ("spray",Program::Spray), ("bristle",Program::Bristle),
        ("water",Program::Water), ("leaf",Program::Leaf),
        ("ring",Program::Ring), ("star",Program::Star),
    ] {
        let raw = json!({"name":"合成笔头","tip":kind,"size":48,"hardness":0.69,
            "advanced":{"enabled":true,"shape":{"enabled":true,"flipX":true},
            "dual":{"enabled":true,"tip":kind,"size":0.5,"flipY":true}}});
        let b = legacy_parameters(&raw).unwrap();
        assert!(b.has_procedural() && b.independent_dual());
        assert_eq!((b.scatter,b.grain,b.airbrush_hz,b.wetness),(0.,0.,0.,0.));
        assert_eq!(b.shape,TipShape::Procedural { kind:model, flip_x:true, flip_y:false });
        let second = b.dual.as_ref().unwrap();
        assert_eq!(second.shape,TipShape::Procedural { kind:model, flip_x:false, flip_y:true });
        assert!(second.tip.is_none() && b.tip.is_none());
        let shelf=import("procedural.json",&serde_json::to_vec(&json!([raw])).unwrap()).unwrap();
        assert_eq!(shelf[0].brush,b);
        let mut temp=b.clone();
        temp.prepare_procedural();
        assert_eq!(temp.tip.as_ref().unwrap().width(),96);
        assert_eq!(temp.dual.as_ref().unwrap().tip.as_ref().unwrap().width(),64);
        assert_eq!(temp.style_only(),b);
        let named=serde_json::to_value(&temp).unwrap();
        assert!(named["tip"].is_null() && named["dual"]["tip"].is_null());
        assert_eq!(serde_json::from_value::<Brush>(named).unwrap(),b);
    }
    let fallback = legacy_parameters(&json!({"tip":"round","advanced":{"enabled":true,
        "dual":{"enabled":true}}})).unwrap();
    assert_eq!(fallback.dual.unwrap().shape,Program::Chalk.shape());
}

#[test]
fn wet_edges_use_the_stronger_enabled_source_and_the_authored_width() {
    use mousedraw_ink::WetEdges;
    let mut raw = parameters();
    raw["stroke-properties"]["wet-edges"] = json!(0.4375);
    let bytes = zip(&[("properties.json", raw.to_string().as_bytes())]);
    let p = import("edge.prbr", &bytes).unwrap().remove(0);
    assert!(!p.warnings.iter().any(|s| s.contains("湿边")));
    for t in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
        let brush = p.for_tool(t);
        assert_eq!(brush.controls.wet_edges, Some(WetEdges { strength: 0.4375, width: 0.12 }));
        assert_eq!(brush.has_wet_edges(t), t != Tool::Smudge);
    }
    for (painter, advanced, paint, value, expected) in [
        (false,false,true,0.81,None),
        (false,true,false,0.81,None),
        (true,false,true,0.81,Some((0.5,0.12))),
        (true,true,false,0.81,Some((0.5,0.27))),
        (true,true,true,0.35,Some((0.5,0.27))),
        (true,true,true,0.81,Some((0.81,0.27))),
        (false,true,true,0.81,Some((0.81,0.27))),
    ] {
        let raw = json!({"tip":"round","size":19,
            "painter":{"version":1,"enabled":painter,"wetEdges":0.5},
            "advanced":{"enabled":advanced,"paint":{"enabled":paint,"edgeWidth":0.27,"wetEdges":value}}
        });
        let b = legacy_parameters(&raw).unwrap();
        assert_eq!(b.controls.wet_edges, expected.map(|(strength,width)| WetEdges { strength, width }));
        let saved = serde_json::to_vec(&b).unwrap();
        let restored: Brush = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.normalized().controls.wet_edges, b.controls.wet_edges);
    }
}

#[test]
fn deposition_is_bound_to_the_source_switch_and_separate_from_bleed_glaze() {
    use mousedraw_ink::Deposition;
    let mut raw = parameters();
    raw["stroke-properties"]["adhesion"] = json!(0.375);
    raw["stroke-properties"]["glaze-strokes"] = json!(0.625);
    raw["bleed-properties"] = json!({"bleed-glaze":0.25});
    let bytes = zip(&[("properties.json",raw.to_string().as_bytes())]);
    let preset = import("contact.prbr", &bytes).unwrap().remove(0);
    let expected = Some(Deposition { adhesion: 0.375, glaze: 0.625 });
    for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
        let b = preset.for_tool(tool);
        assert_eq!(b.controls.deposition, expected);
        assert_eq!(b.bleed_glaze, 0.25);
        assert_eq!(b.has_deposition(tool), tool != Tool::Smudge);
    }
    for enabled in [false, true] {
        let b = legacy_parameters(&json!({"tip":"round","painter":{
            "version":1, "enabled":enabled, "adhesion":0.375, "glaze":0.625, "bleedGlaze":0.25
        }})).unwrap();
        assert_eq!(b.controls.deposition, if enabled { expected } else { None });
        assert_eq!(b.bleed_glaze, if enabled { 0.25 } else { 0. });
        let bytes = serde_json::to_vec(&b).unwrap();
        let stored = serde_json::from_slice::<Brush>(&bytes).unwrap().normalized();
        assert_eq!(stored.controls.deposition, b.controls.deposition);
    }
    let b = legacy_parameters(&json!({"tip":"round","painter":{
        "enabled":true,"adhesion":-0.1,"glaze":7.5
    }})).unwrap();
    assert_eq!(b.controls.deposition, Some(Deposition { adhesion: 0., glaze: 1. }));
}

#[test]
fn active_painter_effects_and_tool_dependent_flat_deposits_pick_the_correct_walker() {
    use mousedraw_ink::Sampling;
    for (extra,expected) in [
        (json!({"pressureOpacity":true}),Sampling::Classic),
        (json!({"advanced":{"enabled":true,"texture":{"enabled":false,"noise":0.8}}}),Sampling::Classic),
        (json!({"advanced":{"enabled":true,"texture":{"enabled":true,"noise":0.8}}}),Sampling::Native),
        (json!({"advanced":{"enabled":true,"transfer":{"enabled":true,"opacity":{"source":"pressure"}}}}),Sampling::Native),
        (json!({"painter":{"version":1,"enabled":true,"rotation":0.27}}),Sampling::Classic),
        (json!({"ratio":0.45,"painter":{"version":1,"enabled":true,"rotation":0.27}}),Sampling::Native),
        (json!({"painter":{"version":1,"enabled":true,"flowJitter":0.1}}),Sampling::Native),
        (json!({"painter":{"version":1,"enabled":true,"wetEdges":0.1}}),Sampling::Native),
        (json!({"tilt":true}),Sampling::Native),
    ] {
        let mut raw=json!({"tip":"round","painter":{"version":1,"enabled":true}});
        raw.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let b=legacy_parameters(&raw).unwrap();
        assert_eq!(b.clone().for_precision(false).sampling,expected,"{raw}");
        assert_eq!(b.for_precision(true).sampling,Sampling::Native,"{raw}");
    }
    let bytes=serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":{
        "name":"合成工具","tip":"round","flow":1.,"painter":{"version":1,"enabled":true,
            "deposit":"flat","tools":{"erase":{"size":7,"opacity":0.79,"flow":0.12}}}
    }})).unwrap();
    let p=import("tools.mdbrush",&bytes).unwrap().remove(0);
    assert_eq!(p.for_tool(Tool::Brush).for_precision(false).sampling,Sampling::Classic);
    assert_eq!(p.for_tool(Tool::Eraser).for_precision(false).sampling,Sampling::Native);
    let properties=json!({"display-name":"合成专业开关","head-properties":{"flow":0.3},
        "stroke-properties":{"paint-opacity":0.79},"dynamics-properties":{},"source-properties":{}});
    let data=zip(&[("properties.json",properties.to_string().as_bytes())]);
    let imported=import("idle.prbr",&data).unwrap().remove(0).for_tool(Tool::Brush);
    assert_eq!(imported.clone().for_precision(false).sampling,Sampling::Classic);
    assert_eq!(imported.for_precision(true).sampling,Sampling::Native);
}

#[test]
fn old_import_selects_sampling_from_active_sections_and_preserves_it_per_tool() {
    use mousedraw_ink::Sampling;
    for (extra, source, eight, sixteen) in [
        (json!({}), Sampling::Legacy, Sampling::Classic, Sampling::Native),
        (json!({"advanced":{"enabled":true,"inputs":{"enabled":false}}}),
            Sampling::Legacy, Sampling::Classic, Sampling::Native),
        (json!({"advanced":{"enabled":true,"shape":{"enabled":true}}}),
            Sampling::Native, Sampling::Native, Sampling::Native),
        (json!({"painter":{"enabled":true,"rotation":0.7}}),
            Sampling::Native, Sampling::Native, Sampling::Native),
        (json!({"painter":{"enabled":false}}),
            Sampling::Classic, Sampling::Classic, Sampling::Classic),
    ] {
        let mut source_json = json!({"name":"合成轨迹","tip":"round","hardness":0.6,"tilt":true});
        source_json.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let data = serde_json::to_vec(&json!({"format":"MouseDrawBrush/1","brush":source_json})).unwrap();
        let first = import("one.mdbrush", &data).unwrap().remove(0);
        let second = import("renamed.mdbrush", &data).unwrap().remove(0);
        assert_eq!(first.brush, second.brush);
        assert_eq!(first.brush.sampling, source);
        for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            let b = first.for_tool(tool);
            assert_eq!(b.clone().for_precision(false).sampling, eight);
            assert_eq!(b.clone().for_precision(true).sampling, sixteen);
            assert_eq!(b, second.for_tool(tool));
        }
        assert_eq!(first.brush.sampling, source);
    }
    let data = zip(&[("properties.json", parameters().to_string().as_bytes())]);
    let b = import("test.prbr", &data).unwrap().remove(0).brush;
    assert_eq!(b.sampling, Sampling::Native);
    assert!(!b.classic_random);
}

#[test]
fn painter_rotation_tilt_and_stroke_start_variations_keep_their_units() {
    let mut data = parameters();
    data["head-properties"]["rotation"] = json!(-0.42);
    data["dynamics-properties"]["tilt - offset"] = json!(0.65);
    data["jitter-properties"]["color-start hue"] = json!(0.5);
    data["jitter-properties"]["start-angle"] = json!(0.125);
    data["bleed-properties"] = json!({"bleed-dryout":0.37,"bleed-glaze":0.22,"bleed-rate":0.48});
    let bytes = zip(&[("properties.json", data.to_string().as_bytes())]);
    let b = import("tip.prbr", &bytes).unwrap().remove(0).brush;
    assert_eq!(b.rotation, -0.42);
    assert_eq!(b.tilt_offset, 0.65);
    assert_eq!(b.start_hue_jitter, std::f32::consts::FRAC_PI_2);
    assert_eq!(b.start_angle_jitter, std::f32::consts::FRAC_PI_8);
    assert_eq!(
        [b.dryout, b.bleed_glaze, b.bleed_spread],
        [0.37, 0.22, 0.48]
    );
}

#[test]
fn shelf_import_keeps_three_shape_inputs_and_separate_opacity_and_flow() {
    use mousedraw_ink::InputSource;
    let data = json!({
        "name": "合成输入响应", "tip": "round", "minSize": 0.375,
        "pressureSize": true, "pressureOpacity": true,
        "dynamics": {"size":[0,1,1,0], "flow":[0,0.75,1,0]},
        "advanced": {
            "enabled": true,
            "shape": {"enabled":true,
                "size":{"source":"speed","minimum":0.25,"invert":true,"jitter":0.15,
                    "curve":[0,1,0.5,0.75,1,0],
                    "extra":[{"source":"pressure"},{"source":"tilt"},{"source":"fade"}]
                }
            },
            "transfer":{"enabled":true,
                "flow":{"source":"off", "extra":[{"source":"fade","minimum":0.2}]},
                "opacity":{"source":"pressure","minimum":0.125,"extra":[{"source":"progress"}]}
            }
        }
    });
    let b = import("json", &serde_json::to_vec(&data).unwrap()).unwrap().remove(0).brush;
    assert_eq!(b.controls.size.len(), 3);
    assert_eq!(b.controls.size[0].source, InputSource::Speed);
    assert_eq!(b.controls.size[1].source, InputSource::Pressure);
    assert_eq!(b.controls.size[2].source, InputSource::Tilt);
    assert!(b.controls.size[0].invert);
    assert_eq!(b.controls.size[0].curve.sample(0.5), 0.25);
    assert_eq!(b.controls.size[0].jitter, 0.15);
    assert_eq!(b.controls.flow[0].source, InputSource::Off);
    assert_eq!(b.controls.flow[1].source, InputSource::Fade);
    assert_eq!(b.controls.opacity[0].source, InputSource::Pressure);
    assert_eq!(b.controls.opacity[1].source, InputSource::Progress);
    assert_eq!(b.controls.opacity[0].minimum, 0.125);
    assert_eq!(b.minimum_size, 0.375);
    assert_eq!(b.dynamics.size.sample(0.5), 0.5);
    assert_eq!(b.dynamics.flow.sample(0.), 0.25);
    assert!(b.dynamics.velocity_size.0.is_empty() && !b.tilt);
    assert_eq!(b.size_jitter, 0.);
}

#[test]
fn shelf_import_maps_color_cluster_controls_and_bounded_additional_inputs() {
    use mousedraw_ink::InputSource;
    let data = json!({
        "name":"合成多粒", "tip":"round", "count":2,
        "painter":{"enabled":true,"rotation":-0.21,"tiltOffset":0.42},
        "advanced":{"enabled":true,
            "shape":{"enabled":true,"angle":"fade","range":90,"projection":true,
                "roundness":{"source":"tilt"},"spacing":{"source":"pressure"}},
            "scatter":{"enabled":true,"both":false,"maxCount":7,"range":0.8,
                "amount":{"source":"speed","invert":true,
                    "extra":[{"source":"pressure"},{"source":"tilt"},{"source":"fade"}]}},
            "color":{"enabled":true,"mix":0.4,"perTip":false,"temperature":-0.3,
                "hue":90,"purity":0.12,"background":{"source":"progress"}},
            "inputs":{"enabled":true,"steps":85}
        }
    });
    let b = import("json", &serde_json::to_vec(&data).unwrap())
        .unwrap()
        .remove(0)
        .brush;
    assert!(b.projection && !b.scatter_both && !b.color_per_tip);
    assert_eq!((b.count, b.scatter, b.fade_steps), (7, 0.8, 85));
    assert_eq!(b.controls.count.len(), 3);
    assert_eq!(b.controls.count[0].source, InputSource::Speed);
    assert!(b.controls.count[0].invert);
    assert_eq!(b.controls.count[2].source, InputSource::Tilt);
    assert_eq!(b.controls.angle, InputSource::Fade);
    assert_eq!(b.controls.roundness[0].minimum, 0.25);
    assert_eq!(b.controls.background[0].source, InputSource::Progress);
    assert_eq!(b.controls.spacing[0].source, InputSource::Pressure);
    assert_eq!(b.hue_shift, std::f32::consts::FRAC_PI_2);
    assert_eq!(
        [
            b.rotation,
            b.tilt_offset,
            b.background_mix,
            b.temperature,
            b.purity
        ],
        [-0.21, 0.42, 0.4, -0.3, 0.12]
    );
}

#[test]
fn painter_tool_slots_and_screen_space_curves() {
    let data = zip(&[("properties.json", parameters().to_string().as_bytes())]);
    let items = import("pen.PRBR", &data).unwrap();
    let preset = &items[0];
    assert_eq!(preset.name, "合成轮廓");
    assert_eq!(preset.brush.size, 128.0);
    assert_eq!(preset.brush.hardness, 0.75);
    assert_eq!(preset.brush.profile_span, 3.0);
    assert!(preset.brush.pressure_size && !preset.brush.pressure_opacity);
    assert!((preset.brush.dynamics.size.sample(0.5) - 0.7).abs() < 1e-6);
    assert_eq!(preset.brush.dynamics.stroke_size.sample(0.4), 1.0);
    assert_eq!(preset.brush.color_pickup, 0.61);
    assert_eq!(preset.brush.angle_jitter, std::f32::consts::FRAC_PI_2);
    assert_eq!(preset.for_tool(Tool::Eraser).size, 256.0);
    assert_eq!(preset.for_tool(Tool::Eraser).opacity, 0.4);
    assert_eq!(preset.for_tool(Tool::Smudge).flow, 0.175);
    assert_eq!(preset.for_tool(Tool::Brush), preset.brush);
}

#[test]
fn shaped_source_keeps_the_unedited_16_bit_alpha_and_reopens_without_double_mapping() {
    let mut raw = parameters();
    let nodes = json!([0, 0.75, 1, 0.25]);
    raw["source-properties"] = json!({"custom-head":"a.png", "head - profile":nodes});
    let input = [0, 1, 12345, 65535];
    let pixels = alpha_image(&input);
    let data = zip(&[("properties.json", raw.to_string().as_bytes()), ("a.png", &pixels)]);
    let mut preset = import("synthetic.prbr", &data).unwrap().remove(0);
    let old = legacy_parameters(&json!({
        "tip":"round", "painter":{"enabled":true, "profile":nodes}
    })).unwrap();
    assert!(old.has_head_profile());
    for _ in 0..2 {
        let b = &mut preset.brush;
        assert_eq!(old.controls.head_profile, b.controls.head_profile);
        assert!(!b.supports_ink6());
        let id = b.tip.as_ref().unwrap().source_id();
        b.prepare_procedural();
        let head = b.tip.as_ref().unwrap();
        head.prepare();
        assert_eq!(head.mip(0).2, [0, 16384, 22556, 49151]);
        assert_eq!(head.coverage(), input);
        assert_eq!(head.source_id(), id);
        preset = serde_json::from_slice(&serde_json::to_vec(&preset).unwrap()).unwrap();
    }
    let mut b = preset.for_tool(Tool::Eraser);
    b.controls.head_profile = Default::default();
    b.prepare_procedural();
    assert_eq!(b.tip.unwrap().mip(0).2, input);
}

#[test]
fn malformed_profile_warns_on_import_and_never_silently_changes_an_action() {
    let mut raw = parameters();
    for malformed in [json!([0, 1, 1]), json!([1, 0, 0, 1]), json!([0, 0, 1, false]),
        json!(vec![0.; 66])] {
        raw["source-properties"]["head - profile"] = malformed.clone();
        let data = zip(&[("properties.json", raw.to_string().as_bytes())]);
        let preset = import("bad.prbr", &data).unwrap().remove(0);
        assert!(!preset.brush.has_head_profile());
        assert!(preset.warnings.iter().any(|s| s.contains("笔尖覆盖曲线")));
        let action = json!({"tip":"round", "painter":{"enabled":true,"profile":malformed}});
        assert!(!parameter_only(&action));
        assert!(legacy_parameters(&action).is_err());
    }
    for (enabled, nodes) in [(false, json!([0, 0.75, 1, 0.25])), (true, json!([0, 1, 1, 0]))] {
        let action = json!({"tip":"round", "painter":{"enabled":enabled, "profile":nodes}});
        assert!(!legacy_parameters(&action).unwrap().has_head_profile());
    }
}

#[test]
fn legacy_shelves_and_unembedded_prbr_sources_recreate_the_same_material_and_flips() {
    use mousedraw_ink::{Program, TipShape};
    for (id, name, mode, expected, ratio) in [
        ("brush_head_proko_pencil","grain",0,Program::Pencil,0.58),
        ("brush_head_flat_oval","grain",0,Program::FinePencil,0.38),
        ("head_charcoal_fine","chalk",0,Program::Charcoal,1.),
        ("head_charcoal_cloudy","chalk",0,Program::CloudCharcoal,0.9),
        ("brush_head_charcoal_square","pastel",0,Program::SquareCharcoal,0.77),
        ("head_ink_bleed","water",0,Program::InkWash,1.),
        ("head_copic_flat","flat",0,Program::Marker,0.52),
        ("head_copic_flat","flat",2,Program::StreakMarker,0.52),
    ] {
        let mut raw=parameters();
        raw["display-name"]=json!("Synthetic Pencil");
        raw["source-properties"]["head"]=json!(format!("sources/{id}"));
        raw["texture-properties"]=json!({"style":mode});
        let archive=zip(&[("properties.json",raw.to_string().as_bytes())]);
        let mut pen=import("synthetic.prbr",&archive).unwrap().remove(0).brush;
        assert!(pen.tip.is_none());
        assert_eq!((pen.shape,pen.ratio),(expected.shape(),ratio));
        if expected==Program::InkWash {assert_eq!(pen.wetness,0.63);}
        pen.size=32.5;
        pen.prepare_procedural();
        let mut source=json!({"tip":name,"sourceTip":id,"size":32.5,"hardness":0.75,
            "painter":{"enabled":true,"mapping":if mode==2 {"warp"} else {"fixed"}},
            "advanced":{"enabled":true,"shape":{"enabled":true,"flipX":true},
                "dual":{"enabled":true,"tip":name,"flipY":true,"size":1.,"hardness":0.75}}});
        let mut b=legacy_parameters(&source).unwrap();
        assert_eq!(b.shape,TipShape::Procedural{kind:expected,flip_x:true,flip_y:false});
        assert_eq!(b.dual.as_ref().unwrap().shape,
            TipShape::Procedural{kind:expected,flip_x:false,flip_y:true});
        b.prepare_procedural();
        let normal=pen.tip.as_ref().unwrap().coverage();
        let xmirror=b.tip.as_ref().unwrap().coverage();
        let ymirror=b.dual.as_ref().unwrap().tip.as_ref().unwrap().coverage();
        for y in 0..65 {for x in 0..65 {
            assert_eq!(normal[y*65+x], xmirror[y*65+64-x]);
            assert_eq!(normal[y*65+x], ymirror[(64-y)*65+x]);
        }}
        source["painter"]["enabled"]=json!(false);
        let disabled=legacy_parameters(&source).unwrap();
        assert_ne!(disabled.shape,b.shape);
        source["painter"]["enabled"]=json!(true);
        source["tip"]=json!("spray");
        assert!(matches!(legacy_parameters(&source).unwrap().shape,
            TipShape::Procedural{kind:Program::Spray,..}));
    }
}

#[test]
fn a_real_custom_head_overrides_a_symbolic_painter_source_without_replacing_the_archive() {
    let mut raw=parameters();
    raw["source-properties"]=json!({"head":"head_charcoal_fine","custom-head":"coverage.png"});
    let pixels=alpha_image(&[123,50491,38222]);
    let data=zip(&[("properties.json",raw.to_string().as_bytes()),("coverage.png",&pixels)]);
    let mut b=import("synthetic.prbr",&data).unwrap().remove(0).brush;
    assert!(!b.has_procedural());
    b.prepare_procedural();
    assert_eq!(b.tip.unwrap().coverage(),&[123,50491,38222]);
}

#[test]
fn legacy_material_settings_enable_flat_transfer_only_when_requested() {
    use mousedraw_ink::{Contact,Paper};
    let mut raw=parameters();
    raw["head-properties"]["style"]=json!(1);
    raw["source-properties"]["custom-stroke texture"]=json!("paper.png");
    raw["texture-properties"]=json!({"pressure":0.75,"stretch":1.8});
    let paper=alpha_image(&[65535,322,1234,17892]);
    let data=zip(&[("properties.json",raw.to_string().as_bytes()),("paper.png",&paper)]);
    let preset=import("flat.prbr",&data).unwrap().remove(0);
    for tool in [Tool::Brush,Tool::Smudge,Tool::Eraser] {
        let b=preset.for_tool(tool);
        assert_eq!(b.paper,Some(Paper{depth:0.75,stretch:1.8}));
        assert!(b.flat_flow() && b.paper_enabled());
        assert_eq!(b.clone().for_precision(true).contact,Contact::Fine);
        assert_eq!(b.for_precision(false).contact,Contact::Standard);
    }
    for (enabled,mode,flat) in [(true,"flat",true),(false,"flat",false),(true,"build",false)] {
        let b=legacy_parameters(&json!({"tip":"round","size":13,"flow":0.25,
            "painter":{"enabled":enabled,"deposit":mode}})).unwrap();
        assert_eq!(b.flat_flow(),flat);
    }
}

#[test]
fn embedded_material_motion_matches_prbr_and_legacy_json_on_all_three_tools() {
    use mousedraw_ink::{PaperMapping, PaperMotion};
    let texels = [122, 0, 21953, 64536];
    let paper = alpha_image(&texels);
    let source = format!("data:image/png;base64,{}", STANDARD.encode(&paper));
    for (id, name, mapping) in [
        (0, "fixed", PaperMapping::Fixed),
        (1, "rotate", PaperMapping::Rotate),
        (2, "warp", PaperMapping::Warp),
    ] {
        let expected = PaperMotion {
            mapping, relative: true, phase: 0.31, scale: 0.13, angle: 0.67, offset: 0.81,
        };
        let mut raw = parameters();
        raw["source-properties"]["custom-stroke texture"] = json!("paper.png");
        raw["texture-properties"] = json!({"style":id, "scale-size":true, "pressure":0.5});
        raw["jitter-properties"] = json!({
            "texture-start-position":0.31, "texture-scale":0.13,
            "texture-angle":0.67, "texture-position":0.81
        });
        let bytes = zip(&[("properties.json", raw.to_string().as_bytes()), ("paper.png", &paper)]);
        let prbr = import("synthetic.prbr", &bytes).unwrap().remove(0);
        let brush = json!({
            "name":"合成动态纸面", "tip":"round", "size":43, "paper":"sample", "paperSample":source,
            "painter":{"version":1, "enabled":true, "mapping":name, "relative":true,
                "phase":0.31, "textureScale":0.13, "textureAngle":0.67, "textureOffset":0.81}
        });
        let legacy = import("sample.json", &serde_json::to_vec(&json!([brush])).unwrap()).unwrap().remove(0);
        for preset in [prbr, legacy] {
            assert!(!preset.warnings.iter().any(|s| s.contains("固定纸面")));
            for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
                let b = preset.for_tool(tool);
                assert_eq!(b.controls.paper_motion, Some(expected));
                assert!(b.moving_paper() && !b.supports_ink6());
                assert_eq!(b.texture.as_ref().unwrap().coverage(), &texels);
            }
            let encoded = serde_json::to_vec(&preset).unwrap();
            let restored: Preset = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(restored.brush.controls.paper_motion, Some(expected));
            assert_eq!(restored.brush.texture.unwrap().coverage(), &texels);
        }
    }
}

#[test]
fn paper_recipes_keep_prbr_identity_texture_profiles_and_legacy_orientation() {
    use mousedraw_ink::{PaperKind,PaperMapping,PaperBlend};
    let profile = json!([0,1,0.25,0.75,0.25,0.25,1,0]);
    for (symbol,name,kind) in [
        ("texture_4","fibre",PaperKind::Fibre), ("texture_10","graphite",PaperKind::Graphite),
        ("texture_11","paper",PaperKind::Paper), ("brush_texture_smooth_metal","metal",PaperKind::Metal),
        ("brush_texture_rough_rock","rock",PaperKind::Rock)
    ] {
        let mut parameters = parameters();
        parameters["source-properties"] = json!({"stroke texture":symbol, "stroke texture - profile":profile});
        parameters["texture-properties"] = json!({"style":2,"pressure":0.5,"stretch":3.5,"invert":true});
        let bytes = zip(&[("properties.json", parameters.to_string().as_bytes())]);
        let preset = import("generated.prbr",&bytes).unwrap().remove(0);
        let action = legacy_parameters(&json!({"tip":"round","paper":name,"profile":profile,
            "paperStretch":3.5,"textureDepth":0.5,"painter":{"enabled":true,"mapping":"warp","invert":true}
        })).unwrap();
        for b in [&preset.brush,&action] {
            assert!(b.texture.is_none() && b.paper_enabled() && b.moving_paper());
            assert_eq!(b.grain,0.);
            let p = b.controls.paper_recipe.as_ref().unwrap();
            assert_eq!(p.source,Some(kind));
            assert_eq!(p.profile.0,vec![[0.,0.],[0.25,0.25],[0.25,0.75],[1.,1.]]);
            assert_eq!(b.controls.paper_motion.unwrap().mapping,PaperMapping::Warp);
            assert!(b.controls.paper_surface.unwrap().invert && !p.invert);
            assert_eq!(b.paper.unwrap().stretch,3.5);
        }
    }
    for (key,mode) in [("multiply",PaperBlend::Multiply), ("height",PaperBlend::Height),
        ("subtract",PaperBlend::Subtract),("burn",PaperBlend::Burn),
        ("contrast",PaperBlend::Contrast), ("light",PaperBlend::Light)]
    {
        let b = legacy_parameters(&json!({"tip":"square","paper":"fibre",
            "advanced":{"enabled":true,"texture":{"enabled":true,"mode":key,"noise":0.6,
                "invert":true,"brightness":-0.2,"contrast":0.4}}
        })).unwrap();
        assert!(b.has_paper_source() && b.paper.is_none());
        let p = b.controls.paper_recipe.unwrap();
        assert_eq!((p.mode,p.invert,p.brightness,p.contrast,p.noise),(mode,true,-0.2,0.4,0.6));
    }
}

#[test]
fn external_texture_profile_and_inversion_keep_the_full_original_sample() {
    let codes = [177,17131,65514];
    let paper = alpha_image(&codes);
    let mut raw = parameters();
    raw["source-properties"] = json!({"custom-stroke texture":"tile.png","stroke texture":"texture_11",
        "stroke texture - profile":[0,0.8,1,0.1]});
    raw["texture-properties"] = json!({"invert":true});
    let bytes = zip(&[("properties.json",raw.to_string().as_bytes()),("tile.png",&paper)]);
    let brush = import("sample.prbr",&bytes).unwrap().remove(0).brush;
    assert_eq!(brush.texture.as_ref().unwrap().coverage(),&codes);
    let p = brush.controls.paper_recipe.as_ref().unwrap();
    assert_eq!(p.source,None);
    assert_eq!(p.profile.0.len(),2);
    assert!(brush.controls.paper_surface.unwrap().invert);
    let stored = serde_json::to_vec(&brush.style_only()).unwrap();
    let decoded = serde_json::from_slice::<Brush>(&stored).unwrap().with_resources_from(&brush);
    assert_eq!(decoded,brush);
    for bad in [json!("not-a-material"),json!("sample"),json!(true)] {
        assert!(legacy_parameters(&json!({"tip":"round","paper":bad})).is_err());
    }
    assert!(legacy_parameters(&json!({"tip":"round","paper":"metal","profile":[0,1,1]})).is_err());
}

#[test]
fn old_page_textures_are_post_accumulation_masks_without_enabling_advanced_input() {
    use mousedraw_ink::Sampling;
    let base = json!({"tip":"round","name":"合成纸面","paper":"graphite","paperStrength":0.6});
    let mut image = base.clone();
    image["paper"] = json!("sample");
    image["paperSample"] = json!(format!("data:image/png;base64,{}",STANDARD.encode(alpha_image(&[25,52002]))));
    for raw in [base, image] {
        let old = import("paper.json", &serde_json::to_vec(&raw).unwrap()).unwrap().remove(0).brush;
        assert!(old.controls.paper_recipe.as_ref().unwrap().after_stroke);
        assert_eq!(old.clone().for_precision(false).sampling,Sampling::Classic);
        assert_eq!(old.clone().for_precision(true).sampling,Sampling::Native);
        assert!(old.dynamic_ceiling() && !old.paper_enabled());
        let saved = serde_json::to_vec(&old).unwrap();
        assert_eq!(serde_json::from_slice::<Brush>(&saved).unwrap().normalized(),old);
        for (name,settings) in [
            ("painter",json!({"enabled":true,"version":1})),
            ("advanced",json!({"enabled":true,"texture":{"enabled":true,"perTip":true}})),
        ] {
            let mut changed = raw.clone();
            changed[name] = settings;
            let b = import("paper.json", &serde_json::to_vec(&changed).unwrap()).unwrap().remove(0).brush;
            assert!(b.controls.paper_recipe.as_ref().is_none_or(|p| !p.after_stroke));
            assert_eq!(b.paper_enabled(),name=="painter");
            assert_eq!(b.tip_grain(),name=="advanced");
        }
    }
}

#[test]
fn paper_treatment_preserves_once_inverted_source_bytes_and_merges_with_motion() {
    use mousedraw_ink::PaperSurface;
    let paper = alpha_image(&[0, 12345, 65535]);
    let source = format!("data:image/png;base64,{}", STANDARD.encode(&paper));
    let mut raw = parameters();
    raw["source-properties"]["custom-stroke texture"] = json!("paper.png");
    raw["texture-properties"] = json!({
        "style":2, "softness":0.4, "structure":0.63, "invert":true,
    });
    raw["dynamics-properties"]["tilt - gradation"] = json!(0.3);
    let bytes = zip(&[("properties.json", raw.to_string().as_bytes()), ("paper.png", &paper)]);
    let prbr = import("sample.prbr", &bytes).unwrap().remove(0);
    let old = json!([{
        "name":"合成反相纸面","size":43,"tip":"round","paper":"sample","paperSample":source,
        "painter":{"version":1, "enabled":true, "mapping":"warp", "invert":true,
            "softness":0.4, "structure":0.63, "gradation":0.3}
    }]);
    let legacy = import("sample.json", old.to_string().as_bytes()).unwrap().remove(0);
    for preset in [prbr, legacy] {
        let b = preset.for_tool(Tool::Brush);
        assert_eq!(b.controls.paper_surface,
            Some(PaperSurface { softness: 0.4, structure: 0.63, invert: false }));
        assert_eq!(b.texture.as_ref().unwrap().coverage(), &[65535, 53190, 0]);
        assert!(b.prepared_paper_required() && b.moving_paper() && !b.supports_ink6());
        assert!(!preset.warnings.iter().any(|s| s.contains("倾斜渐变")));
        assert_eq!(b.controls.paper_gradation, Some(0.3));
        let mut active = b.clone();
        active.tilt = true;
        assert!(active.tilted_paper());
        active.tilt = false;
        assert!(!active.tilted_paper());
        let bytes = serde_json::to_vec(&active).unwrap();
        let restored = serde_json::from_slice::<Brush>(&bytes).unwrap();
        assert_eq!(restored.controls.paper_gradation, Some(0.3));
    }
}

#[test]
fn inactive_material_controls_do_not_change_tip_texture_or_closed_fill() {
    let source = format!("data:image/png;base64,{}", STANDARD.encode(alpha_image(&[781, 55322])));
    for (enabled, fill, tip, motion) in [
        (false, false, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, false, false, true),
    ] {
        let raw = json!([{
            "name":"合成固定纸面", "tip":"round", "size":32, "paper":"sample", "paperSample":source,
            "painter":{"version":1,"enabled":enabled,"fill":fill,"mapping":"warp","gradation":0.6},
            "advanced":{"enabled":true,"texture":{"enabled":true,"perTip":tip}}
        }]);
        let b = import("synthetic.json", raw.to_string().as_bytes()).unwrap().remove(0).brush;
        assert_eq!(b.moving_paper(), motion);
        assert_eq!(b.controls.paper_motion.is_some(), motion);
        assert_eq!(b.controls.paper_gradation.is_some(), motion);
        assert_eq!(b.texture.unwrap().coverage(), &[781, 55322]);
    }
}

#[test]
fn pack_resolves_inner_heads_and_outer_paper_with_no_loss_of_16_bit_alpha() {
    let mut raw = parameters();
    raw["source-properties"] =
        json!({ "custom-head": "tip", "custom-stroke texture": "linen.png" });
    let primary = alpha_image(&[203, 65001, 24009]);
    let texture = alpha_image(&[65535, 0]);
    let inner = zip(&[
        ("shapes/properties.json", raw.to_string().as_bytes()),
        ("shapes/tip.png", &primary),
    ]);
    let mut missing = parameters();
    missing["source-properties"]["custom-head"] = json!("absent.png");
    let pack = zip(&[
        ("index.json", br#"{"title":"Synthetic"}"#),
        ("entry.prbr", &inner),
        ("resources/linen.png", &texture),
        ("invalid/properties.json", missing.to_string().as_bytes()),
    ]);
    let presets = import("set.przp", &pack).unwrap();
    assert_eq!(presets.len(), 1);
    let p = &presets[0];
    assert_eq!(p.group.as_deref(), Some("Synthetic"));
    assert_eq!(
        p.brush.tip.as_ref().unwrap().coverage(),
        &[203, 65001, 24009]
    );
    assert_eq!(p.brush.texture.as_ref().unwrap().coverage(), &[65535, 0]);
    assert!(p.warnings.iter().any(|s| s.contains("跳过")));
}

#[test]
fn missing_custom_head_is_not_silently_replaced() {
    let mut raw = parameters();
    raw["source-properties"]["custom-head"] = json!("absent");
    let data = zip(&[("properties.json", raw.to_string().as_bytes())]);
    assert!(import("prbr", &data).is_err());
    assert!(import("json", raw.to_string().as_bytes()).is_err());
}

#[test]
fn archive_rejects_traversal_oversize_and_cumulative_work() {
    let data = zip(&[
        ("properties.json", parameters().to_string().as_bytes()),
        ("part.png", b"ok"),
    ]);
    let mut forged = data.clone();
    let dir = data.windows(4).position(|p| p == b"PK\x01\x02").unwrap();
    forged[dir + 24..dir + 28].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(import("x.prbr", &forged).is_err());
    let mut unsafe_name = data.clone();
    for (pos, bytes) in data.windows(8).enumerate() {
        if bytes == b"part.png" {
            unsafe_name[pos..pos + 8].copy_from_slice(b"../a.png");
        }
    }
    assert!(import("x.prbr", &unsafe_name).is_err());
    let mut tiny = Budget {
        expanded: 1,
        ..Default::default()
    };
    assert!(archive::Pack::open(&data, &mut tiny).is_err());
    let mut tiny = Budget {
        files: 1,
        ..Default::default()
    };
    assert!(archive::Pack::open(&data, &mut tiny).is_err());
}

#[test]
fn old_shelf_and_json_array_produce_equivalent_dual_tips() {
    let source = format!(
        "data:image/png;base64,{}",
        STANDARD.encode(alpha_image(&[12, 59321]))
    );
    let record = json!({
        "name": "合成图章", "tip": "sample", "sample": source, "size": 33,
        "angle": 90, "paper": "sample", "paperSample": source,
        "advanced": { "enabled": true,
            "shape": { "enabled": true, "angle": "stylus" },
            "dual": { "enabled": true, "tip": "sample", "size": 0.25, "flip": true },
            "taper": { "enabled": true, "start": 9, "end": 28, "unit": "pixels" }
        }
    });
    let envelope = json!({"format":"MouseDrawBrush/1","brush":record});
    let shelf = import("example.mdbrush", envelope.to_string().as_bytes()).unwrap();
    let array = import("example.json", json!([record]).to_string().as_bytes()).unwrap();
    let b = &shelf[0].brush;
    assert_eq!(*b, array[0].brush);
    assert_eq!(b.angle, std::f32::consts::FRAC_PI_2);
    assert!(b.follow_azimuth);
    assert_eq!(b.taper_end, 28.0);
    assert_eq!(b.dual.as_ref().unwrap().independent, Some(mousedraw_ink::DualStroke::default()));
    assert_eq!(
        b.dual.as_ref().unwrap().tip.as_ref().unwrap().coverage(),
        &[59321, 12]
    );
    assert_eq!(b.tip.as_ref().unwrap().coverage(), &[12, 59321]);
    let bytes = serde_json::to_vec(&shelf[0]).unwrap();
    assert_eq!(serde_json::from_slice::<Preset>(&bytes).unwrap().brush, *b);

    let mut both = record;
    both["advanced"]["shape"]["flipX"] = json!(true);
    let mirrored = import("synthetic.json", json!([both]).to_string().as_bytes()).unwrap().remove(0);
    let b = mirrored.brush;
    assert_eq!(b.tip.unwrap().coverage(), &[59321, 12]);
    assert_eq!(b.dual.unwrap().tip.unwrap().coverage(), &[59321, 12]);
}

#[test]
fn dual_legacy_controls_import_as_independent_drivers_with_their_own_limits() {
    use mousedraw_ink::{DualMode, InputSource};
    let raw = json!({"tip":"round","size":12,"minSize":0.25,"pressureSize":false,
        "dynamics":{"size":[0,0.75,1,0]},
        "advanced":{"enabled":true,"dual":{"enabled":true,"mode":"screen","tip":"pixel",
            "spacing":0.25,"count":12.5,"scatter":4.5,"both":false,
            "flow":0.375,"follow":true,"size":7,"ratio":0.001,
            "diameter":{"extra":[{"source":"speed"}]},
            "amount":{"source":"pressure","extra":[{"source":"tilt"},{"source":"fade"},{"source":"speed"}]},
            "spread":{"source":"progress","invert":true}
        }}});
    let b = legacy_parameters(&raw).unwrap();
    assert!(!b.pressure_size && b.dynamics.size.0.is_empty());
    assert!(b.independent_dual());
    let tip = b.dual.as_ref().unwrap();
    assert_eq!((tip.scale, tip.ratio, tip.hardness, tip.mode), (5., 0.02, 0.8, DualMode::Screen));
    let d = tip.independent.as_ref().unwrap();
    assert_eq!((d.spacing, d.count, d.scatter, d.flow), (0.25, 12, 4.5, 0.375));
    assert!(d.press && d.follow && !d.both);
    assert_eq!(d.diameter.len(), 2);
    assert_eq!(d.diameter[0].source, InputSource::Pressure);
    assert_eq!(d.diameter[0].minimum, 0.25);
    assert_eq!(d.diameter[0].curve.sample(0.), 0.25);
    assert_eq!(d.diameter[1].source, InputSource::Speed);
    assert_eq!(d.amount.len(), 3);
    assert_eq!(d.amount[0].minimum, 0.2);
    assert!(d.spread[0].invert);
    assert_eq!(legacy_parameters(&raw).unwrap().normalized(), b);
    let mut off = raw;
    off["advanced"]["enabled"] = json!(false);
    assert!(legacy_parameters(&off).unwrap().dual.is_none());
}

#[test]
fn no_external_resource_resolution_and_no_arbitrary_json() {
    assert!(import("x.mdbrush", br#"{"name":"demo","tip":"round"}"#).is_err());
    assert!(
        import(
            "x.json",
            br#"[{"name":"demo","tip":"sample","sample":"https://invalid.invalid/tip.png"}]"#
        )
        .is_err()
    );
    assert!(
        import(
            "x.json",
            br#"{"format":"MouseDrawBrush/9","brush":{"name":"x","tip":"round"}}"#
        )
        .is_err()
    );
    let huge = vec![json!({"name":"synthetic","tip":"round"}); MAX_PRESETS + 1];
    assert!(import("json", &serde_json::to_vec(&huge).unwrap()).is_err());
    let nested = format!("{}0{}", "[".repeat(49), "]".repeat(49));
    assert!(import("json", nested.as_bytes()).is_err());
}

fn word(n: u16) -> Vec<u8> {
    n.to_be_bytes().to_vec()
}
fn long(n: u32) -> Vec<u8> {
    n.to_be_bytes().to_vec()
}

fn block(data: &[u8], align: bool) -> Vec<u8> {
    let mut v = long(data.len() as u32);
    v.extend(data);
    if align {
        v.resize(v.len().next_multiple_of(4), 0);
    }
    v
}

fn unicode(s: &str) -> Vec<u8> {
    let mut b = long(s.encode_utf16().count() as u32);
    for unit in s.encode_utf16() {
        b.extend(word(unit));
    }
    b
}

fn bitmap() -> Vec<u8> {
    // 3 x 1 native-range 16-bit alpha, one literal PackBits run.
    [
        long(0),
        long(0),
        long(1),
        long(3),
        word(16),
        vec![1],
        word(7),
        vec![5],
        word(0),
        word(1),
        word(32768),
    ]
    .concat()
}

#[test]
fn abr_legacy_ellipses_samples_and_malformed_runs() {
    let ellipse = [long(0), word(10), word(36), word(50), word(90), word(85)].concat();
    let v1 = [word(1), word(1), word(1), block(&ellipse, false)].concat();
    let b = import("one.ABR", &v1).unwrap().remove(0).brush;
    assert_eq!(b.ratio, 0.5);
    assert_eq!(b.hardness, 0.85);
    assert!((b.angle - 1.5 * std::f32::consts::PI).abs() < 1e-5);
    let sampled = [long(0), word(9), unicode("合成"), vec![0; 9], bitmap()].concat();
    let mut v2 = [word(2), word(1), word(2), block(&sampled, false)].concat();
    let samples = import("abr", &v2).unwrap();
    assert_eq!(samples[0].name, "合成");
    assert_eq!(
        samples[0].brush.tip.as_ref().unwrap().coverage(),
        &[0, 2, 65535]
    );
    let offset = v2.len() - 7;
    v2[offset] = 129;
    assert!(import("abr", &v2).is_err());
}

fn keyed(key: &str) -> Vec<u8> {
    let mut data = long(if key.len() == 4 { 0 } else { key.len() as u32 });
    data.extend(key.as_bytes());
    data
}

fn descriptor(class: &str, fields: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut d = [unicode(""), keyed(class), long(fields.len() as u32)].concat();
    for (key, bytes) in fields {
        d.extend(keyed(key));
        d.extend(bytes);
    }
    d
}

fn tagged(tag: &str, data: Vec<u8>) -> Vec<u8> {
    [tag.as_bytes().to_vec(), data].concat()
}
fn section(name: &str, data: Vec<u8>) -> Vec<u8> {
    tagged("8BIM", tagged(name, block(&data, true)))
}

#[test]
fn custom_bristles_match_on_legacy_import_action_and_dynamic_abr_with_both_heads() {
    use mousedraw_ink::{Bristles, BundleShape, Program, TipShape};
    let percent = |n: f64| tagged("UntF#Prc", n.to_be_bytes().to_vec());
    let labels = [
        "round point", "round blunt", "round curve", "round angle", "round fan",
        "flat point", "flat blunt", "flat curve", "flat angle", "flat fan",
    ];
    for (i, name) in labels.into_iter().enumerate() {
        let shape = BundleShape::ALL[i];
        let bundle = Bristles::new(shape, [0.7, 0.4, 0.3, 0.2, 0.8]);
        let kind = Program::Bundle(bundle);
        let expected = TipShape::Procedural { kind, flip_x: true, flip_y: false };
        let other = TipShape::Procedural { kind, flip_x: false, flip_y: true };
        let raw = json!({"name":"合成毛束","tip":"bristle","size":43,
            "fibers":{"shape":name, "density":0.7, "length":0.4, "clumping":0.3,
                "thickness":0.2, "stiffness":0.8},
            "advanced":{"enabled":true, "shape":{"enabled":true, "flipX":true},
                "dual":{"enabled":true, "tip":"bristle", "flipY":true}}});
        let shelf = import("test.json", &serde_json::to_vec(&json!([raw])).unwrap()).unwrap();
        let mut action = legacy_parameters(&raw).unwrap();
        assert_eq!(action, shelf[0].brush);
        assert_eq!(action.shape, expected);
        assert_eq!(action.dual.as_ref().unwrap().shape, other);
        assert!(!action.supports_ink6());

        let brush = |mirror_y| descriptor("dBrush", &[
            ("Dmtr", tagged("UntF#Pxl", 43_f64.to_be_bytes().to_vec())),
            ("Shp ", tagged("long", long(i as u32))),
            ("Dnst", percent(70.)), ("Lngt", percent(40.)), ("clumping", percent(30.)),
            ("thickness", percent(20.)), ("stiffness", percent(80.)),
            ("flipX", tagged("bool", vec![1])), ("flipY", tagged("bool", vec![u8::from(mirror_y)])),
            ("physics", tagged("bool", vec![1])),
        ]);
        let dual = descriptor("dual", &[
            ("useDualBrush", tagged("bool", vec![1])), ("Flip", tagged("bool", vec![1])),
            ("Brsh", tagged("Objc", brush(true))),
        ]);
        let preset = descriptor("preset", &[
            ("Nm  ", tagged("TEXT", unicode("合成毛束"))),
            ("Brsh", tagged("Objc", brush(false))), ("dualBrush", tagged("Objc", dual)),
        ]);
        let desc = descriptor("null", &[("Brsh",
            tagged("VlLs", [long(1), tagged("Objc", preset)].concat()))]);
        let data = [word(10), word(2), section("desc", [long(16), desc].concat())].concat();
        let mut abr = import("bundle.abr", &data).unwrap().remove(0).brush;
        assert_eq!(abr.shape, expected);
        assert_eq!(abr.dual.as_ref().unwrap().shape, other);
        assert_eq!(abr.ratio, if i >= 5 { 0.67 } else { 1. });
        assert!(abr.follow_direction && abr.projection && abr.grain == 0.);
        abr.prepare_procedural();
        action.prepare_procedural();
        assert_eq!(abr.tip, action.tip);
    }
    let b = legacy_parameters(&json!({"tip":"bristle"})).unwrap();
    assert_eq!(b.shape, Program::Bristle.shape());
    let b = legacy_parameters(&json!({"tip":"bristle","fibers":{}})).unwrap();
    assert_eq!(b.shape, Program::Bundle(Bristles::default()).shape());
    assert!(legacy_parameters(&json!({"tip":"bristle","fibers":{"shape":"unknown"}})).is_err());
}

#[test]
fn abr_modern_versions_join_descriptors_by_id_not_section_order() {
    let shape = descriptor(
        "sampledBrush",
        &[
            ("sampledData", tagged("TEXT", unicode("mask"))),
            ("Dmtr", tagged("UntF#Pxl", 61f64.to_be_bytes().to_vec())),
            ("Rndn", tagged("UntF#Prc", 85f64.to_be_bytes().to_vec())),
        ],
    );
    let preset = descriptor(
        "preset",
        &[
            ("Nm  ", tagged("TEXT", unicode("交叉引用"))),
            ("Brsh", tagged("Objc", shape)),
            ("Wtdg", tagged("bool", vec![1])),
            ("Nose", tagged("bool", vec![1])),
            (
                "toolOptions",
                tagged(
                    "Objc",
                    descriptor("MixB", &[("flow", tagged("long", long(25)))]),
                ),
            ),
        ],
    );
    let desc = descriptor(
        "null",
        &[(
            "Brsh",
            tagged("VlLs", [long(1), tagged("Objc", preset)].concat()),
        )],
    );
    for major in [6, 7, 9, 10] {
        for minor in [1, 2] {
            let head = [
                vec![4],
                b"mask".to_vec(),
                vec![0; if minor == 1 { 10 } else { 264 }],
                bitmap(),
            ]
            .concat();
            let bytes = [
                word(major),
                word(minor),
                section("desc", [long(16), desc.clone()].concat()),
                section("samp", block(&head, true)),
            ]
            .concat();
            let p = import("x.abr", &bytes).unwrap().remove(0);
            assert_eq!(p.name, "交叉引用");
            assert!(p.brush.tip_grain());
            assert_eq!(p.brush.controls.paper_recipe.as_ref().unwrap().noise, 0.73);
            assert_eq!(p.brush.controls.wet_edges, Some(mousedraw_ink::WetEdges {
                strength: 0.72, width: 0.12,
            }));
            assert_eq!(p.brush.flow, 0.25);
            assert_eq!(p.brush.ratio, 0.85);
            assert_eq!(p.brush.tip.unwrap().coverage(), &[0, 2, 65535]);
        }
    }
}

#[test]
fn image_budget_is_charged_before_allocating_pixels() {
    let mut small = Budget {
        pixels: 2,
        ..Default::default()
    };
    let bytes = alpha_image(&[200, 0, 400]);
    assert!(mask::decode(&bytes, mask::Use::Head, false, &mut small).is_err());
    let mut normal = Budget::default();
    assert!(normal.pixels(4097, 1).is_err());
    assert!(normal.pixels(u32::MAX, u32::MAX).is_err());
    assert!(normal.pixels(1, 0).is_err());
}

#[test]
fn truncated_headers_and_unknown_extensions_fail_without_panicking() {
    let bitmap = bitmap();
    let zip = zip(&[("properties.json", parameters().to_string().as_bytes())]);
    let image = alpha_image(&[0, 65535]);
    for (name, data) in [("abr", bitmap), ("prbr", zip), ("png", image)] {
        for n in 0..data.len().min(65) {
            let _ = import(name, &data[..n]);
        }
    }
    assert!(import("image.svg", b"<svg/>").is_err());
}

#[test]
fn sequence_preserves_straight_color_and_orients_all_heads() {
    let source = |value| {
        let raw = ImageBuffer::from_fn(2, 1, |x, _| {
            Rgba([value, x as u16, 300_u16, 900_u16 + x as u16])
        });
        let mut data = Cursor::new(Vec::new());
        DynamicImage::ImageRgba16(raw)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        format!(
            "data:image/png;base64,{}",
            STANDARD.encode(data.into_inner())
        )
    };
    let mut record = json!({
        "name":"测试", "tip":"sample", "sampleColor":true, "sample":source(231),
        "sequence":{"enabled":true,"mode":"shuffle","hold":7,"images":[source(989)]},
        "advanced":{"enabled":true,"shape":{"enabled":true, "flipX":true}}
    });
    let brush = import("json", &serde_json::to_vec(&record).unwrap())
        .unwrap()
        .remove(0)
        .brush;
    let seq = brush.sequence.as_ref().unwrap();
    assert_eq!(seq.mode, mousedraw_ink::SequenceMode::Shuffle);
    assert_eq!(seq.repeat, 7);
    assert_eq!(seq.tips.len(), 2);
    for (index, value) in [231, 989].into_iter().enumerate() {
        let head = brush.tip_at(index).unwrap();
        assert_eq!(head.coverage(), [901, 900]);
        assert_eq!(head.rgb().unwrap(), [[value, 1, 300], [value, 0, 300]]);
    }
    record["sequence"]["images"] = json!(vec![source(321); 24]);
    assert!(import("json", &serde_json::to_vec(&record).unwrap()).is_err());
}

#[test]
fn ribbon_import_keeps_original_pixels_proportions_and_orientation_once() {
    let source = |a: u16| format!("data:image/png;base64,{}", STANDARD.encode(alpha_image(&[a, 231])));
    let mut record = json!({
        "name":"合成条带", "tip":"sample", "sample": source(4101),
        "sequence":{"enabled":true,"mode":"pressure","images":[source(50003)]},
        "advanced":{"enabled":true,"shape":{"enabled":true,"flipX":true,"flipY":true}},
        "ribbon":{"aspect":[0.5,3.0],"scale":2.4}
    });
    let decode = |v:&serde_json::Value| import("json", &serde_json::to_vec(v).unwrap());
    let b = decode(&record).unwrap().remove(0).brush;
    assert!(b.has_ribbon());
    assert!(!b.supports_ink6());
    let r = b.controls.ribbon.as_ref().unwrap();
    assert!(r.enabled && r.flip_x && r.flip_y && r.stable_width);
    assert_eq!(r.aspect, vec![0.5, 3.]);
    assert_eq!(r.scale, 2.4);
    assert_eq!(b.tip_at(0).unwrap().coverage(), [4101, 231]);
    assert_eq!(b.tip_at(1).unwrap().coverage(), [50003, 231]);
    assert_eq!(b.sequence.as_ref().unwrap().mode, mousedraw_ink::SequenceMode::Pressure);
    assert!(legacy_parameters(&record).is_err());
    let reopened: mousedraw_ink::Brush =
        serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
    assert_eq!(reopened, b);
    record["ribbon"]["enabled"] = json!(false);
    let off = decode(&record).unwrap().remove(0).brush;
    assert!(!off.has_ribbon());
    assert!(!off.controls.ribbon.as_ref().unwrap().stable_width);
    assert_eq!(off.tip_at(0).unwrap().coverage(), [231,4101]);
    assert_eq!(off.tip_at(1).unwrap().coverage(), [231,50003]);
    for bad in [json!([1.]),json!([1.,0.]),json!([1.,65.]),json!([1.,"2"])] {
        record["ribbon"]["aspect"] = bad;
        assert!(decode(&record).is_err());
    }
}

#[test]
fn prbr_keeps_vertical_pressure_edges_and_rejects_invalid_profiles_in_isolation() {
    let preset=|nodes:serde_json::Value|{
        let mut source=parameters();
        source["dynamics-properties"]["pressure profile - size"]=nodes;
        let bytes=serde_json::to_vec(&source).unwrap();
        let archive=zip(&[("properties.json",&bytes)]);
        import("curve.prbr",&archive).unwrap().remove(0)
    };
    // PRBR ordinates increase downwards. An equal input coordinate is an
    // authored step, including when the adjacent regions are both flat.
    let valid=preset(json!([0,0.75,0.5,0.75,0.5,0.25,1,0.25]));
    let original=serde_json::to_vec(&valid).unwrap();
    let restored:Preset=serde_json::from_slice(&original).unwrap();
    for tool in [Tool::Brush,Tool::Eraser,Tool::Smudge] {
        let b=restored.for_tool(tool);
        assert_eq!(b.dynamics.size.0,[[0.,0.25],[0.5,0.25],[0.5,0.75],[1.,0.75]]);
        assert_eq!(b.dynamics.size.sample(0.5),0.25);
        assert_eq!(b.dynamics.size.sample(0.5_f32.next_up()),0.75);
        assert_eq!(b.clone().normalized(),b);
    }
    assert_eq!(serde_json::to_vec(&restored).unwrap(),original);
    for bad in [json!([0,1,0.8,0.5,0.2,0.3]),json!([0,1,0.5,0.5,1]),
        json!([0,1,"bad",0]),json!(vec![0;66])] {
        let rejected=preset(bad);
        assert!(rejected.brush.dynamics.size.0.is_empty());
        assert!(!rejected.brush.pressure_size);
        assert_eq!(rejected.brush.dynamics.stroke_size,valid.brush.dynamics.stroke_size);
        assert!(rejected.warnings.iter().any(|v|v.contains("动态曲线")));
    }
}

#[test]
fn narrow_legacy_pressure_calibration_survives_import_and_round_trip() {
    for (low, high, expected) in [(0., 0.01, 0.02_f32), (0.5, 0.51, 0.51), (0.98, 0.9, 0.99)] {
        let raw = json!({
            "name":"合成压力窗口", "tip":"round", "minSize":0.0, "curve":2.0,
            "advanced": { "enabled":true, "inputs":{"enabled":true, "low":low, "high":high} }
        });
        let brush = import("json", &serde_json::to_vec(&raw).unwrap()).unwrap().remove(0).brush;
        assert_eq!(brush.pressure_high, expected);
        assert_eq!(brush.size_response(expected), 1.);
        assert_eq!(brush.size_response(low as f32), 0.);
        let saved = serde_json::to_vec(&brush).unwrap();
        let copy = serde_json::from_slice::<mousedraw_ink::Brush>(&saved).unwrap().normalized();
        assert_eq!(copy, brush);
    }
}

#[test]
fn advanced_inputs_keep_their_units_and_only_enabled_overrides() {
    let raw = json!({
        "name":"校准", "tip":"round",
        "advanced":{
            "enabled":true,
            "shape":{"enabled":true,"angle":"initial"},
            "dual":{"enabled":true,"mode":"hard"},
            "taper":{"enabled":true,"unit":"percent","start":24,"end":35,"keepPoint":true},
            "inputs":{"enabled":true,"low":0.1,"high":0.9,"pressureSmooth":0.75,
                "fixedX":true,"tiltX":30,"tiltY":60,"fixedAngle":true,"angle":90,
                "fixedPressure":true,"pressure":0.37,"damping":0.25}
        }
    });
    let brush = import("json", &serde_json::to_vec(&raw).unwrap())
        .unwrap()
        .remove(0)
        .brush;
    assert_eq!(brush.taper_unit, mousedraw_ink::TaperUnit::Percent);
    assert_eq!(brush.taper_start, 24.0);
    assert!(brush.keep_point && brush.follow_initial);
    assert_eq!(brush.pressure_low, 0.1);
    assert_eq!(brush.pressure_high, 0.9);
    assert_eq!(brush.pressure_smoothing, 0.75);
    assert_eq!(brush.fixed_pressure, Some(0.37));
    assert_eq!(brush.fixed_tilt_x, Some(30_f32.to_radians()));
    assert!(brush.fixed_tilt_y.is_none());
    assert_eq!(brush.fixed_angle, Some(90_f32.to_radians()));
    assert_eq!(brush.dual.unwrap().mode, mousedraw_ink::DualMode::Hard);
}

#[test]
fn painter_accepts_small_zip64_end_records_but_rejects_spoofed_counts() {
    let mut data = zip(&[("properties.json", parameters().to_string().as_bytes())]);
    let mut end = data.split_off(data.len() - 22);
    let offset = data.len() as u64;
    data.extend(b"PK\x06\x06");
    data.extend(44_u64.to_le_bytes());
    data.extend([45, 0, 45, 0]);
    data.extend([0; 8]);
    data.extend(1_u64.to_le_bytes());
    data.extend(1_u64.to_le_bytes());
    for start in [12, 16] {
        let value = u32::from_le_bytes(end[start..start + 4].try_into().unwrap());
        data.extend(u64::from(value).to_le_bytes());
    }
    data.extend(b"PK\x06\x07");
    data.extend(0_u32.to_le_bytes());
    data.extend(offset.to_le_bytes());
    data.extend(1_u32.to_le_bytes());
    end[8..20].fill(255);
    data.extend(end);
    assert_eq!(import("zip64.prbr", &data).unwrap().len(), 1);
    data[offset as usize + 24] = 2;
    assert!(import("zip64.prbr", &data).is_err());
}
