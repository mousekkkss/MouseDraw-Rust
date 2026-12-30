use super::*;

fn pen(kind: Program, size: f32) -> Brush {
    Brush { size, hardness: 1., shape: kind.shape(), contact: Contact::Legacy,
        pressure_size: false, ..Default::default() }
}

#[test]
fn bundle_cache_keys_are_canonical_finite_and_round_trip_named_settings() {
    let defaults = Bristles::default();
    assert_eq!(defaults.values(), [0.6, 0.55, 0.24, 0.26, 0.62]);
    assert_eq!(serde_json::from_str::<Bristles>("{}").unwrap(), defaults);
    let malformed = Bristles::new(BundleShape::RoundPoint, [
        -0., f32::NAN, -3., 4., f32::INFINITY,
    ]);
    let safe = Bristles::new(BundleShape::RoundPoint, [0., 0.55, 0., 1., 0.62]);
    assert_eq!(malformed, safe);
    let encoded = serde_json::to_value(safe).unwrap();
    assert!(encoded.get("words").is_none());
    assert_eq!(encoded["density"], 0.);
    assert_eq!(encoded["shape"], "RoundPoint");
    assert_eq!(serde_json::from_value::<Bristles>(encoded).unwrap(), safe);
    let mut values = defaults.values();
    values[1] = f32::from_bits(values[1].to_bits() + 1);
    let precise = Bristles::new(defaults.shape, values);
    assert_ne!(precise, defaults);
    assert_eq!(precise.values(), values);
}

#[test]
fn all_ten_envelopes_and_five_sliders_affect_the_generated_contact_only() {
    let make = |bundle| {
        let mut b = pen(Program::Bundle(bundle), 48.);
        assert!(!b.supports_ink6());
        assert_eq!(b.procedural_bytes(), 6 * 96 * 96 + 32768);
        b.prepare_procedural();
        let texture = b.tip.as_ref().unwrap();
        assert!(texture.is_generated());
        let saved = serde_json::to_vec(&b).unwrap();
        let mut reopened: Brush = serde_json::from_slice(&saved).unwrap();
        assert!(reopened.tip.is_none());
        reopened.prepare_procedural();
        assert_eq!(texture, reopened.tip.as_ref().unwrap());
        texture.clone()
    };
    let mut heads = Vec::new();
    let defaults = Bristles::default();
    for shape in BundleShape::ALL {
        let head = make(Bristles::new(shape, defaults.values()));
        assert!(!heads.contains(&head), "{shape:?}");
        assert!(head.coverage().iter().any(|&v| v > 0 && v < 65535));
        heads.push(head);
    }
    for k in 0..5 {
        let mut settings = defaults.values();
        settings[k] = 0.;
        let low = make(Bristles::new(defaults.shape, settings));
        settings[k] = 1.;
        let high = make(Bristles::new(defaults.shape, settings));
        assert_ne!(low, high, "{k}");
    }
}

#[test]
fn geometric_heads_match_integrated_areas_and_landmark_sections() {
    // Areas are derived independently by integrating y dx on each curved
    // boundary, or using the annulus and sector formulas. Source area = 4.
    let ring = std::f64::consts::PI * 1.86 * 0.058 + 0.285 * (0.78 * 0.78 - 0.64 * 0.64);
    for (kind, area) in [(Program::Star, 61. / 75.), (Program::Leaf, 1.0280933333),
        (Program::Ring, ring)] {
        for size in [14., 32.5, 100., 256.] {
            let mut b = pen(kind, size);
            b.prepare_procedural();
            let head = b.tip.unwrap();
            let n = head.width() as usize;
            let sum: u64 = head.coverage().iter().map(|&v| u64::from(v)).sum();
            let actual = 4. * sum as f64 / (65535. * (n * n) as f64);
            assert!((actual - area).abs() < 0.0015, "{kind:?} {n} {actual} {area}");
            assert!(head.coverage().iter().any(|&a| a != 0 && a != 65535));
            if n != 200 { continue; }
            let at = |x: usize, y: usize| head.coverage()[n*y+x];
            match kind {
                Program::Star => {
                    assert_eq!([at(99, 10), at(170, 100), at(100, 188)], [65535; 3]);
                    assert_eq!([at(99, 99), at(149, 149)], [65535, 0]);
                }
                Program::Leaf => {
                    assert_eq!([at(40, 120), at(160, 70)], [65535; 2]);
                    assert_eq!([at(40, 70), at(160, 120)], [0; 2]);
                }
                Program::Ring => {
                    assert_eq!([at(100, 7), at(49, 49)], [65535; 2]);
                    assert_eq!([at(100, 100), at(100, 24), at(150, 49), at(49, 150)], [0; 4]);
                }
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn asymmetric_geometric_heads_reflect_with_the_stroke_at_either_precision() {
    for kind in [Program::Star, Program::Leaf, Program::Ring] {
        for high in [false, true] {
            let b = pen(kind, 25.).for_precision(high);
            let mut flipped = b.clone();
            flipped.shape = TipShape::Procedural { kind, flip_x: true, flip_y: true };
            let mut left = Grid::blank(7);
            let mut right = Grid::blank(17);
            run(&mut left, Tool::Brush, b, &[point(40.5, 20.5)]);
            run(&mut right, Tool::Brush, flipped, &[point(40.5, 20.5)]);
            let mut differs = false;
            for y in 6..=34 {
                for x in 26..=54 {
                    differs |= left.at(x,y) != right.at(x,y);
                    // Opposite interpolation directions can move the final
                    // 16-bit rounding by a single least significant bit.
                    assert!(left.at(x,y)[3].abs_diff(right.at(80-x,40-y)[3]) <= 1);
                }
            }
            assert_eq!(differs, kind != Program::Star);
            assert!(left.writes > 0 && right.writes > 0);
        }
    }
}

#[test]
fn pencil_and_chalk_preserve_the_source_draw_order_and_the_full_range_of_byte_alpha() {
    // Separate integer reference including rejected specks and the four
    // transparent corners. Compare only the fully covered central square,
    // independent of the platform's circular antialiasing at the edge.
    for (kind, power) in [(Program::Grain, 3), (Program::Chalk, 1),
        (Program::Pastel, 2), (Program::Flat, 1), (Program::Water, 1)]
    {
        let mut b = pen(kind, 32.);
        b.prepare_procedural();
        let tip = b.tip.unwrap();
        assert_eq!((tip.width(), tip.height()), (64,64));
        let mut state = 942_u64;
        let mut random = || {
            state ^= (state << 13) & 0xffff_ffff;
            state ^= state >> 17;
            state ^= (state << 5) & 0xffff_ffff;
            state as f64 * (1. / 4294967296.)
        };
        for (i, &word) in tip.coverage().iter().enumerate() {
            let v = random();
            let gain = match kind {
                Program::Chalk => if v <= 0.37 { 0. } else { random() },
                Program::Flat => 0.77 + 0.23*v,
                Program::Water => 0.48 + 0.52*v,
                _ => v.powi(power),
            };
            let (x,y) = (i%64, i/64);
            if (15..49).contains(&x) && (15..49).contains(&y) {
                let byte = (255.*gain).round_ties_even() as u16;
                assert_eq!(word, byte*257, "{kind:?} at ({x},{y})");
            }
        }
    }
}

#[test]
fn generated_masks_translate_with_the_tip_and_are_independent_of_stroke_seed() {
    for kind in [Program::Grain,Program::Chalk,Program::Flat,Program::Pastel,
        Program::Water,Program::Spray,Program::Bristle,Program::Bundle(Bristles::default())]
    {
        for high in [false,true] {
            let mut b = pen(kind,16.).for_precision(high);
            b.spacing=2.5;
            let mut a=Grid::blank(5);
            let mut c=Grid::blank(13);
            let mut stroke=Stroke::new(b.clone(), Tool::Brush, INK, 51);
            stroke.push(point(16.5,20.5),&mut a);
            stroke.finish_at(point(56.5,20.5),&mut a);
            let mut other=Stroke::new(b, Tool::Brush, INK, 0x7394_abcd);
            other.push(point(16.5,20.5),&mut c);
            let mut partial=false;
            for y in 12..=28 { for x in 8..=24 {
                assert_eq!(a.at(x,y), a.at(x+40,y), "{kind:?} at ({x},{y})");
                assert_eq!(a.at(x,y), c.at(x,y), "{kind:?} at ({x},{y})");
                let alpha=a.at(x,y)[3];
                partial |= alpha>0 && alpha<65535 && alpha%257!=0;
            }}
            assert!(partial, "{kind:?} must retain sub-byte interpolated coverage");
        }
    }
}

#[test]
fn odd_dimension_flips_and_rebuilding_an_edited_temporary_mask_preserve_the_recipe() {
    let mut original=pen(Program::Chalk,32.5);
    original.prepare_procedural();
    let mut flipped=original.clone();
    flipped.shape=TipShape::Procedural{kind:Program::Chalk,flip_x:true,flip_y:true};
    flipped.prepare_procedural();
    let a=original.tip.as_ref().unwrap();
    let b=flipped.tip.as_ref().unwrap();
    assert_eq!((a.width(),b.width()),(65,65));
    assert!(a.coverage().iter().rev().eq(b.coverage()));
    flipped.size=60.;
    flipped.hardness=0.3;
    flipped.prepare_procedural();
    assert_eq!(flipped.tip.as_ref().unwrap().width(),120);
    assert!(!flipped.supports_ink6());
    let mut plain=Brush::default();
    assert!(plain.attach_prepared());
    assert_eq!(plain.procedural_bytes(),0);
    assert!(plain.supports_ink6());
    let mut authored=pen(Program::Flat,72.);
    authored.tip=Texture::new(1,1,vec![23177]);
    authored.prepare_procedural();
    assert_eq!(authored.tip.as_ref().unwrap().coverage(), &[23177]);
    let v=serde_json::to_value(&authored).unwrap();
    assert_eq!(v["tip"]["coverage"][0],23177);
}

#[test]
fn primary_and_secondary_programs_are_individually_interpolated_before_multiplication() {
    for high in [false,true] {
        let a=pen(Program::Flat,20.).for_precision(high);
        let b=pen(Program::Chalk,15.).for_precision(high);
        let dual=Brush { dual:Some(DualTip {
            shape:b.shape, scale:0.75, ratio:1., hardness:b.hardness,
            independent:Some(DualStroke { press:false, scatter:0., ..Default::default() }),
            ..Default::default()
        }), ..a.clone() };
        let mut primary=Grid::blank(8);
        let mut secondary=Grid::blank(13);
        let mut both=Grid::blank(3);
        let path=[point(32.5,20.5)];
        run(&mut primary,Tool::Brush,a,&path);
        run(&mut secondary,Tool::Brush,b,&path);
        run(&mut both,Tool::Brush,dual,&path);
        assert!(both.writes>0);
        for i in 0..W*H {
            let a=u32::from(primary.pixels[i][3]);
            let b=u32::from(secondary.pixels[i][3]);
            let exact=((a*b+32767)/65535) as u16;
            assert!(both.pixels[i][3].abs_diff(exact)<=1,"{i} {a} {b}");
        }
    }
}

#[test]
fn painter_materials_keep_lifted_charcoal_voids_marker_streaks_and_a_dilute_wash() {
    let prepare=|kind| {
        let mut b=pen(kind,32.);
        b.prepare_procedural();
        b.tip.unwrap()
    };
    let pencil=prepare(Program::Pencil);
    let fine=prepare(Program::FinePencil);
    let mut difference=0;
    for (&dark,&light) in fine.coverage().iter().zip(pencil.coverage()) {
        assert!(dark>=light);
        if dark>light { difference+=1; }
    }
    assert!(difference>600);
    for kind in [Program::Pencil,Program::Charcoal,Program::CloudCharcoal,Program::InkWash] {
        let image=prepare(kind);
        assert_eq!(image.coverage()[0],0);
        assert!(image.coverage().iter().any(|&v|v>0));
        if kind==Program::InkWash {
            assert!(image.coverage().iter().all(|&v|v<=35*257));
        }
    }
    let cloud=prepare(Program::CloudCharcoal);
    let core=|y:usize,x:usize|y*64+x;
    let open=(18..46).flat_map(|y|(18..46).map(move|x|(x,y)))
        .filter(|&(x,y)|cloud.coverage()[core(y,x)]==0).count();
    assert!((120..780).contains(&open));
    let plain=prepare(Program::Marker);
    let streak=prepare(Program::StreakMarker);
    let square=prepare(Program::SquareCharcoal);
    let mut lower=0;
    for y in 12..52 { for x in 12..52 {
        let i=core(y,x);
        assert!(plain.coverage()[i]>=232*257);
        assert!(square.coverage()[i]>=45*257);
        assert!(streak.coverage()[i]<=plain.coverage()[i]);
        if streak.coverage()[i]<plain.coverage()[i] { lower+=1; }
    }}
    assert!(lower>1400);
}


fn selected_material(kind: Program, size: f32, sheet: Option<PaperKind>, high: bool) -> Brush {
    let mut b = pen(kind, size);
    b.opacity = 0.79;
    b.flow = 0.68;
    b.spacing = 0.09;
    if let Some(source) = sheet {
        b.texture_strength = 0.73;
        b.paper = Some(Paper::default());
        b.controls.paper_recipe = Some(PaperRecipe {
            source: Some(source), noise: 0.13, ..Default::default()
        });
    }
    b.normalized().for_precision(high)
}

fn first_and_last(b: Brush) -> (u128, Vec<Color>, Vec<Color>) {
    let mut grid = Grid::blank(21);
    let start = std::time::Instant::now();
    let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
    pen.push(InkPoint::new(21.25, 17.5, 0.75, 1000), &mut grid);
    let elapsed = start.elapsed().as_nanos();
    let first = grid.pixels.clone();
    for i in 1..7 {
        pen.push(InkPoint::new(21.25 + i as f32 * 7., 17.5 + i as f32, 0.75, 1000 + 4167*i), &mut grid);
    }
    pen.finish_at(InkPoint::new(71.5, 24., 0., 30169), &mut grid);
    assert!(grid.pixels.iter().any(|c| c[3] > 0));
    (elapsed, first, grid.pixels)
}

fn embedded(tip: Texture) -> Brush {
    let mut brush = Brush {
        size: 22., opacity: 0.79, flow: 0.68, pressure_size: false,
        contact: Contact::Legacy, tip: Some(tip), ..Default::default()
    };
    brush.controls.head_profile = Curve(vec![[0., 0.25], [1., 0.75]]);
    brush
}

#[test]
fn selected_embedded_curve_supplies_a_complete_pyramid_and_exact_first_and_last_pixels() {
    for high in [false, true] {
        for rgb in [false, true] {
            let make = || {
                let words = (0..65 * 67).map(|i| (i * 2579 + 4811) as u16);
                let tip = if rgb {
                    Texture::colored(65, 67, words.map(|a| [a, 3719, 65535 - a, a]).collect())
                } else {
                    Texture::new(65, 67, words.collect())
                };
                embedded(tip.unwrap()).normalized().for_precision(high)
            };
            // Independent sources prevent the control stroke warming this one.
            let (_, first, last) = first_and_last(make());
            let brush = make();
            assert!(!brush.clone().attach_prepared());
            brush.clone().warm_materials(|| true);
            let mut hot = brush.clone();
            assert!(hot.attach_prepared());
            let tip = hot.tip.as_ref().unwrap();
            let reduced = tip.mip(1);
            assert_eq!((reduced.0, reduced.1, reduced.3.is_some()), (33, 34, rgb));
            assert_ne!(tip.mip(0).2[0], 4811);
            assert_eq!(brush.tip.as_ref().unwrap().mip(0).2[0], 4811);
            let (_, ready_first, ready_last) = first_and_last(brush);
            assert_eq!(first, ready_first);
            assert_eq!(last, ready_last);
        }
    }
}

#[test]
fn selected_head_respects_the_small_source_boundary_and_total_budget() {
    let source = |w| Texture::new(w, 512, vec![18017; w as usize * 512]).unwrap();
    let b = embedded(source(512));
    b.clone().warm_materials(|| true);
    assert!(b.clone().attach_prepared());
    let large = embedded(source(513));
    assert!(large.procedural_bytes() < 6 << 20);
    large.clone().warm_materials(|| true);
    assert!(!large.clone().attach_prepared());

    let mut crowded = embedded(source(512));
    let first = crowded.tip.as_ref().unwrap().clone();
    crowded.sequence = Some(TipSequence { tips: vec![first.clone(); 5], ..Default::default() });
    assert!(crowded.procedural_bytes() > 6 << 20);
    crowded.clone().warm_materials(|| true);
    assert!(first.with_profile(&crowded.controls.head_profile, true).is_none());
}

#[test]
fn embedded_preparation_yields_to_cancel_or_a_newer_stroke_without_blocking_it() {
    let tip = Texture::new(7, 5, vec![16751; 35]).unwrap();
    let first = Curve(vec![[0., 0.25], [1., 0.75]]);
    let second = Curve(vec![[0., 0.1], [1., 0.6]]);
    tip.warm_profile(&first, &|| false);
    assert!(tip.with_profile(&first, true).is_none());
    // Simulate an actual raster job changing the curve while the private
    // prefetch is between mapping and reducing. No lock may span this call.
    tip.warm_profile(&first, &|| {
        assert!(tip.with_profile(&first, true).is_none());
        tip.with_profile(&second, false).unwrap().prepare();
        true
    });
    assert!(tip.with_profile(&second, true).is_some());
    assert!(tip.with_profile(&first, true).is_none());
}

#[test]
fn preparing_an_immutable_copy_preserves_first_and_final_words_even_if_cancelled() {
    for high in [false, true] {
        let input = selected_material(Program::Pencil, 32., Some(PaperKind::Fibre), high);
        let encoded = serde_json::to_vec(&input).unwrap();
        let (_, first, last) = first_and_last(input.clone());
        for active in [false, true] {
            input.clone().warm_materials(|| active);
            let (_, a, b) = first_and_last(input.clone());
            assert_eq!(a, first);
            assert_eq!(b, last);
            assert_eq!(serde_json::to_vec(&input).unwrap(), encoded);
        }
    }
}

#[test]
#[ignore = "isolated release process resets the two bounded preparation caches"]
fn paired_first_contact_materials() {
    fn median(mut values: [u128; 11]) -> u128 {
        values.sort_unstable();
        values[5]
    }
    for high in [false, true] {
        for (name, kind, diameter, paper) in [
            ("pencil", Program::Pencil, 58., Some(PaperKind::Graphite)),
            ("marker", Program::StreakMarker, 126., Some(PaperKind::Fibre)),
            ("charcoal", Program::CloudCharcoal, 256., None),
            ("wash", Program::InkWash, 512., Some(PaperKind::Paper)),
        ] {
            let input = selected_material(kind, diameter, paper, high);
            let mut prep = [0; 11];
            let mut down = [[0; 11]; 2];
            for i in 0..11 {
                let mut prior = None;
                for which in [i % 2, 1 - i % 2] {
                    crate::program::clear_measurement_heads();
                    crate::paper::clear_measurement_recipes();
                    if which == 1 {
                        let on_worker = input.clone();
                        prep[i] = std::thread::spawn(move || {
                            let start = std::time::Instant::now();
                            on_worker.warm_materials(|| true);
                            start.elapsed().as_nanos()
                        }).join().unwrap();
                    }
                    let (ns, a, b) = first_and_last(input.clone());
                    down[which][i] = ns;
                    if let Some((before, after)) = &prior {
                        assert_eq!(&a, before);
                        assert_eq!(&b, after);
                    }
                    prior = Some((a, b));
                }
            }
            println!("material name={name} high={high} setup_ns={} cold_ns={} ready_ns={} pairs=11",
                median(prep), median(down[0]), median(down[1]));
        }
    }
}
