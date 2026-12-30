//! Synthetic reference transfers for general, non-circular masks.
use super::*;

fn stamp(high: bool) -> Brush {
    Brush {
        size: 32.,
        shape: TipShape::Rectangle,
        hardness: 1.,
        pressure_size: false,
        spacing: 1. / 32.,
        smudge_strength: 1.,
        ..Brush::studio_default(Tool::Smudge)
    }.for_precision(high)
}

fn split(span: usize) -> Grid {
    let mut grid = Grid::blank(span);
    for (i, p) in grid.pixels.iter_mut().enumerate() {
        *p = if i % W < 32 { [100, 2001, 3, 65535] } else { [50100, 12001, 30003, 65535] };
    }
    grid
}

#[test]
fn neutral_stencil_preserves_dry_transport_and_the_classic_scatter_sequence() {
    use crate::{Contact,Sampling};
    let mut raw = Brush {
        size: 10., hardness: 0.63, spacing: 0.125, pressure_size: false,
        wetness: 0.73, hue_jitter: 0.8, size_jitter: 0.4, scatter: 0.5,
        count: 2, angle_jitter: 1., classic_random: true,
        ..Brush::studio_default(Tool::Smudge)
    };
    raw.controls.neutral_smudge = true;
    raw.controls.match_sampler_random = true;
    let render = |brush:Brush| {
        let mut grid = split(5);
        let mut pen = Stroke::new(brush.clone(), Tool::Smudge, INK, 1);
        let mut live = PreviewSampler::new(brush, Tool::Smudge, INK, 1, grid.size());
        let (mut actual, mut preview) = (vec![],vec![]);
        for p in [point(31.5,20.5), point(33.5,20.5), point(37.5,22.5)] {
            pen.push_into(p,&mut grid,&mut actual);
            live.push_into(p,&mut preview);
        }
        let up = point(39.5,22.5);
        pen.finish_at_into(up,&mut grid,&mut actual);
        live.finish_at_into(up,&mut preview);
        assert_eq!(actual,preview);
        assert_ne!(grid.pixels,split(5).pixels);
        (actual,grid.pixels)
    };
    for high in [false,true] {
        let mask = raw.clone().at_contact(Tool::Smudge,high);
        let brush = raw.clone().at_contact(Tool::Brush,high);
        assert_eq!((brush.wetness,brush.hue_jitter),(0.73,0.8));
        assert_eq!(brush.sampling,Sampling::Classic);
        assert_eq!(mask.sampling,if high { Sampling::Native } else { Sampling::Classic });
        assert_eq!(mask.contact,if high { Contact::Fine } else { Contact::Standard });
        assert_eq!(mask.classic_random,!high);
        assert_eq!((mask.wetness,mask.hue_jitter),(0.,0.));
        assert!(!mask.controls.neutral_smudge);
        assert_eq!(mask,mask.clone().at_contact(Tool::Smudge,!high));
        let dry = Brush{wetness:0.,hue_jitter:0.,..raw.clone()}.for_precision(high);
        let expected = render(dry);
        let actual = render(mask);
        assert_eq!(actual,expected);
        if high {
            assert_eq!(render(raw.clone()),expected);
        } else {
            // Roll five drives the second diameter. A colour roll before it
            // would displace every subsequent scattered contact.
            let roll = |v:u32| (f64::from(v) / 4294967296.) as f32;
            let second = actual.0[1];
            assert!((second.radius-5.*(1.-0.4*roll(2398689233))).abs()<0.00002);
            assert!((second.x-31.5-5.*(2.*roll(745495504)-1.)).abs()<0.00002);
        }
        // Earlier native presets already stored the independent sampling
        // rules and must retain the authored wet/hue behaviour.
        let mut old = raw.clone();
        old.controls.neutral_smudge = false;
        let old = serde_json::to_value(old).unwrap();
        assert!(old["controls"].get("neutral_smudge").is_none());
        let old:Brush = serde_json::from_value(old).unwrap();
        let old = old.at_contact(Tool::Smudge, high);
        assert_eq!(old,brush);
        assert_ne!(render(old).0[1].x,actual.0[1].x);
    }
}

#[test]
fn separate_smear_flow_changes_gain_only_and_never_reapplies_an_old_multiplier() {
    for high in [false, true] {
        for round in [false, true] {
            let mut b = Brush {
                size: 32., pressure_size: false, spacing: 1. / 32.,
                hardness: if round { 0.6 } else { 1. },
                shape: if round { TipShape::Round } else { TipShape::Rectangle },
                smudge_strength: 0.5, ..Brush::studio_default(Tool::Smudge)
            };
            let old = Brush { smudge_strength: 0.25, ..b.clone() };
            let saved = serde_json::to_value(&old).unwrap();
            assert!(saved["controls"].get("smudge_flow").is_none());
            let old = serde_json::from_value::<Brush>(saved).unwrap().for_precision(high);
            assert_eq!(old.smudge_flow(), 1.);
            b.set_smudge_flow(0.5);
            assert!(!b.supports_ink6());
            let bytes = serde_json::to_vec(&b).unwrap();
            let mut b = serde_json::from_slice::<Brush>(&bytes).unwrap().normalized().for_precision(high);
            assert_eq!((b.smudge_strength, b.smudge_flow()), (0.5,0.5));
            assert_eq!((b.sampling,b.contact),(old.sampling,old.contact));
            assert_eq!(b.requires_smudge_tiles(),!round);
            assert_eq!(b.smudge_gain(),old.smudge_gain());
            let paint = |brush: Brush| {
                let mut g = split(5);
                let mut pen = Stroke::new(brush, Tool::Smudge, INK, 71);
                pen.push(point(31.5,20.5), &mut g);
                pen.finish_at(point(34.5,20.5), &mut g);
                g
            };
            let field = paint(b.clone());
            assert_eq!(field.at(34,20)[0],39725);
            assert_eq!(field.pixels,paint(old).pixels);
            b.set_smudge_flow(0.);
            assert_eq!(paint(b.clone()).writes,0);
            b.set_smudge_flow(1.);
            assert!(b.controls.smudge_flow.is_none());
            assert!(b.supports_ink6());
            assert_eq!(paint(b).at(34,20)[0],29350);
        }
    }
}

#[test]
fn smudge_flow_is_canonical_under_repeated_normalization() {
    for (raw,expected) in [(f32::NAN,1.),(f32::INFINITY,1.),(-1.,0.),(0.,0.),(0.23,0.23),(4.,1.)] {
        let mut b = Brush::studio_default(Tool::Smudge);
        b.controls.smudge_flow = Some(raw);
        let b = b.normalized();
        assert_eq!(b.smudge_flow(),expected);
        assert_eq!(b.controls.smudge_flow.is_none(),expected == 1.);
        assert_eq!(b,b.clone().normalized());
    }
}

#[test]
fn scattered_contacts_cannot_move_colour_without_a_physical_drag() {
    assert!(!Brush::studio_default(Tool::Smudge).requires_smudge_tiles());
    for high in [false, true] {
        let b = Brush {
            scatter: 0.28, count: 8, airbrush_hz: 32., angle_jitter: 0.19,
            ..stamp(high)
        };
        assert!(b.requires_smudge_tiles());
        let mut g = split(7);
        let before = g.pixels.clone();
        let mut pen = Stroke::new(b, Tool::Smudge, INK, 41);
        let down = InkPoint::new(31.5, 20.5, 0.7, 1000);
        let held = InkPoint::new(31.5, 20.5, 1., 129000);
        let marks = pen.push(down, &mut g);
        assert_eq!(marks.len(), 8);
        assert!(marks.windows(2).any(|w| w[0].x != w[1].x));
        pen.push(held, &mut g);
        pen.finish_at(InkPoint { pressure: 0., time_us: 170000, ..held }, &mut g);
        assert_eq!(g.writes, 0);
        assert_eq!(g.pixels, before);
    }
}

#[test]
fn one_physical_interval_transports_each_pixel_once_across_a_tile_seam() {
    for high in [false, true] {
        for count in [1, 7] {
            for scatter in [0., 0.08] {
                let b = Brush {count, scatter, ..stamp(high)};
                let mut g = split(5);
                let mut pen = Stroke::new(b, Tool::Smudge, INK, 41);
                pen.push(point(31.5, 20.5), &mut g);
                assert_eq!(g.writes, 0);
                pen.finish_at(point(34.5, 20.5), &mut g);
                // Four overlapping centres and up to 28 actual impressions
                // still constitute one move by three pixels, at gain 0.83.
                for x in 32..=34 {
                    assert_eq!(g.at(x, 20), [8600, 3701, 5103, 65535]);
                }
                assert_eq!(g.at(35, 20), [50100, 12001, 30003, 65535]);
            }
        }
    }
}

#[test]
fn subpixel_flow_builds_a_mask_before_selection_and_alpha_transfer() {
    for high in [false, true] {
        let b = Brush { flow: 0.5, count: 2, ..stamp(high) };
        let mut g = Grid::blank(3);
        g.mask_paint = true;
        let mut selection = vec![0; W * H];
        selection[20 * W + 32] = 40007;
        g.mask = Some(selection);
        g.pixels[20 * W + 31] = [411, 89, 3, 7];
        g.pixels[20 * W + 32] = [17, 9, 239, 50003];
        let mut pen = Stroke::new(b, Tool::Smudge, INK, 8);
        pen.push(point(31.5, 20.5), &mut g);
        pen.finish_at(point(32.5, 20.5), &mut g);
        // Four half-flow marks integrate to 61440 in the working mask.
        // The selection, tool strength and source offset each apply once.
        let weight = (61440.0_f64 * 40007. / 65535.).round();
        let expected = (50003. + (7. - 50003.) * 0.83 * weight / 65535.).round() as u16;
        assert_eq!(g.at(32, 20), [17, 9, 239, expected]);
        assert_eq!(g.at(31, 20), [411, 89, 3, 7]);
        assert_eq!(g.at(33, 20), [0; 4]);
    }
}

#[test]
fn sparse_turn_uses_the_remaining_vector_at_lift_and_never_bridges_a_gap() {
    for high in [false, true] {
        let b = Brush { size: 16., spacing: 1., ..stamp(high) };
        let mut g = Grid::blank(7);
        for (i,p) in g.pixels.iter_mut().enumerate() {
            *p = [(i % W) as u16 * 500, (i / W) as u16 * 1000, 271, 65535];
        }
        let mut pen = Stroke::new(b.clone(), Tool::Smudge, INK, 42);
        let mut live = PreviewSampler::new(b, Tool::Smudge, INK, 42, g.size());
        let mut geometry = vec![];
        let mut visible = vec![];
        for p in [point(20.5,20.5), point(21.5,20.5), point(22.5,20.5), point(22.5,22.5)] {
            pen.push_into(p, &mut g, &mut geometry);
            live.push_into(p, &mut visible);
        }
        let src = g.at(21,20);
        let mut expected = g.at(22,23);
        for c in 0..3 {
            expected[c] = (0.17 * f64::from(expected[c]) + 0.83 * f64::from(src[c])).round() as u16;
        }
        geometry.extend(pen.finish_at(point(22.5,23.5), &mut g));
        live.finish_at_into(point(22.5,23.5), &mut visible);
        assert_eq!(geometry, visible);
        assert_eq!(g.at(22,23), expected);

        let mut separate = Stroke::new(stamp(high), Tool::Smudge, INK, 9);
        let saved = g.pixels.clone();
        separate.push(point(32.5,20.5), &mut g);
        separate.start_segment();
        separate.push(point(58.5,20.5), &mut g);
        separate.finish(&mut g);
        assert_eq!(g.pixels, saved);
    }
}

#[test]
fn clipping_a_round_smudge_preserves_the_mirrored_displacement() {
    for high in [false, true] {
        let b = Brush {
            shape: TipShape::Round, symmetry: Symmetry::ClippedX,
            ..stamp(high)
        };
        let mut g = Grid::blank(11);
        g.pixels.fill([0,0,0,65535]);
        for x in [59, W - 1 - 59] { g.pixels[20 * W + x] = [65535, 20000, 0, 65535]; }
        let mut pen = Stroke::new(b, Tool::Smudge, INK, 72);
        pen.push(point(59.5,20.5), &mut g);
        pen.finish_at(point(62.5,20.5), &mut g);
        for x in [62, W - 1 - 62] {
            assert_eq!(g.at(x,20), [54394,16600,0,65535]);
        }
    }
}
