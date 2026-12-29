//! The inputs, tip planes and textured substrate here are entirely synthetic.
//! The path is defined in screen space and converted to document space once.

use mousedraw_ink::{Brush, InkPoint, Texture, TipShape, Tool};
use std::f32::consts::{PI, TAU};

pub const DOCUMENTS: [[u32; 2]; 4] = [[3840, 2160], [5760, 3240], [7680, 4320], [16384, 16384]];
pub const ZOOM: [u32; 7] = [5, 10, 15, 25, 50, 100, 200];
pub const SEED: u64 = 0x6ef4_2127_493a_0259;
pub const MOVES: usize = 48;
pub const SAMPLES: usize = MOVES + 2;
pub const INTERVAL_US: u64 = 4167;
pub const PREDICTION_US: u64 = 4000;
pub const HOLD: usize = 12;
pub const PATH_WIDTH: f32 = 48.0;

pub struct Preset {
    pub name: &'static str,
    pub tool: Tool,
    pub brush: Brush,
}

fn plane(w: u32, h: u32, tip: bool) -> Texture {
    let texels = (0..w * h)
        .map(|i| {
            let x = i % w;
            let y = i / w;
            let grain = ((x * 5381 + y * 8309 + 71 * x * y) & 0x7fff) as u16;
            let dx = x as f32 * 2.0 / w as f32 - 1.0;
            let dy = y as f32 * 2.0 / h as f32 - 1.0;
            let envelope = if tip {
                ((1.0 - dx * dx - dy * dy) * 3.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            (envelope * f32::from(32768 + grain)).round() as u16
        })
        .collect();
    let image = Texture::new(w, h, texels).unwrap();
    image.prepare();
    image
}

pub fn presets() -> [Preset; 8] {
    let brush = |name, brush| Preset {
        name,
        tool: Tool::Brush,
        brush,
    };
    let wide = |size| Brush {
        size,
        hardness: 0.81,
        spacing: 0.12,
        pressure_opacity: true,
        flow: 0.74,
        minimum_size: 0.32,
        stabilization: 0.35,
        ..Brush::default()
    };
    [
        brush("pen_14", Brush::studio_default(Tool::Brush)),
        brush(
            "marker_126",
            Brush {
                size: 126.,
                shape: TipShape::Rectangle,
                ratio: 0.38,
                angle: 0.47,
                hardness: 0.91,
                spacing: 0.1,
                opacity: 0.71,
                minimum_size: 0.49,
                stabilization: 0.32,
                ..Brush::default()
            },
        ),
        brush("wide_256", wide(256.)),
        brush("wide_512", wide(512.)),
        brush(
            "texture_92",
            Brush {
                size: 92.,
                tip: Some(plane(96, 73, true)),
                texture: Some(plane(64, 64, false)),
                texture_angle: 0.24,
                texture_scale: 0.48,
                texture_strength: 0.71,
                follow_azimuth: true,
                tilt: true,
                grain: 0.14,
                spacing: 0.18,
                size_jitter: 0.13,
                hue_jitter: 0.17,
                stabilization: 0.21,
                ..Brush::default()
            },
        ),
        brush(
            "airbrush_80",
            Brush {
                size: 80.,
                hardness: 0.,
                spacing: 0.29,
                flow: 0.12,
                airbrush_hz: 240.,
                spray_flow: 0.32,
                ..Brush::default()
            },
        ),
        Preset {
            name: "eraser_52",
            tool: Tool::Eraser,
            brush: Brush::studio_default(Tool::Eraser),
        },
        Preset {
            name: "smudge_68",
            tool: Tool::Smudge,
            brush: Brush::studio_default(Tool::Smudge),
        },
    ]
}

pub struct Trial {
    pub name: &'static str,
    pub tool: Tool,
    pub brush: Brush,
    pub zoom: u32,
    pub size: [u32; 2],
    pub points: [InkPoint; SAMPLES],
}

impl Trial {
    pub fn new(preset: &Preset, size: [u32; 2], zoom: u32) -> Self {
        let mut brush = preset.brush.clone();
        let scale = 100.0 / zoom as f32;
        brush.document_per_pixel = scale;
        let hold = if brush.airbrush_hz > 0.0 { HOLD } else { 0 };
        let points = std::array::from_fn(|index| {
            // A stationary airbrush emits one timed dab on each hold sample.
            let step = index - index.saturating_sub(18).min(hold);
            let t = step as f32 / (SAMPLES - 1 - hold) as f32;
            let x = PATH_WIDTH * (t - 0.5);
            let y = 5.0 * (t * TAU).sin() + 1.5 * (3.0 * t * PI).sin();
            let pressure = 0.26 + 0.72 * (t * PI).sin();
            let mut point = InkPoint::new(
                size[0] as f32 * 0.5 + scale * x,
                size[1] as f32 * 0.5 + scale * y,
                pressure,
                INTERVAL_US * index as u64,
            );
            point.tilt_x = 0.35 * (t * TAU).cos();
            point.tilt_y = 0.51 * (t * PI).sin();
            point.azimuth = 0.2 + 4.5 * t;
            point
        });
        Self {
            name: preset.name,
            tool: preset.tool,
            brush: brush.normalized(),
            zoom,
            size,
            points,
        }
    }
}
