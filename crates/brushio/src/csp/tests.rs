use super::*;
use crate::tests::{alpha_image, zip};
use mousedraw_ink::{Color, InkPoint, PreviewSampler, Stroke, Surface, Tool};

fn varint(n: usize) -> Vec<u8> {
    assert!(n < 16_384);
    if n < 128 {
        vec![n as u8]
    } else {
        vec![128 | (n >> 7) as u8, (n & 127) as u8]
    }
}

type Value = (usize, Vec<u8>);

fn string(s: &str) -> Value {
    (13 + 2 * s.len(), s.as_bytes().to_vec())
}
fn number(n: u8) -> Value {
    (1, vec![n])
}
fn blob(bytes: &[u8]) -> Value {
    (12 + 2 * bytes.len(), bytes.to_vec())
}

fn entry(id: u8, fields: Vec<Value>) -> Vec<u8> {
    let mut tags = Vec::new();
    let mut body = Vec::new();
    for (tag, bytes) in fields {
        tags.extend(varint(tag));
        body.extend(bytes);
    }
    let mut entry = varint(tags.len() + body.len() + 1);
    entry.push(id);
    entry.push((tags.len() + 1) as u8);
    entry.extend(tags);
    entry.extend(body);
    entry
}

fn table(name: &str, sql: &str, page: u8) -> Vec<u8> {
    entry(
        page - 1,
        vec![
            string("table"),
            string(name),
            string(name),
            number(page),
            string(sql),
        ],
    )
}

fn leaf(page: &mut [u8], offset: usize, rows: &[Vec<u8>]) {
    page[offset] = 13;
    page[offset + 3..offset + 5].copy_from_slice(&(rows.len() as u16).to_be_bytes());
    let mut pos = page.len();
    for (index, row) in rows.iter().enumerate() {
        pos -= row.len();
        page[pos..pos + row.len()].copy_from_slice(row);
        let ptr = offset + 8 + index * 2;
        page[ptr..ptr + 2].copy_from_slice(&(pos as u16).to_be_bytes());
    }
    page[offset + 5..offset + 7].copy_from_slice(&(pos as u16).to_be_bytes());
}

fn synthetic() -> Vec<u8> {
    synthetic_tool(false)
}

fn synthetic_tool(ribbon: bool) -> Vec<u8> {
    let mut bytes = vec![0; 4096];
    bytes[..16].copy_from_slice(b"SQLite format 3\0");
    bytes[16..18].copy_from_slice(&1024u16.to_be_bytes());
    bytes[56..60].copy_from_slice(&1u32.to_be_bytes());
    leaf(
        &mut bytes[..1024],
        100,
        &[
            table(
                "Node",
                "CREATE TABLE [Node] (NodeName TEXT, NodeVariantId INTEGER, NodeInitVariantID INTEGER)",
                2,
            ),
            table(
                "Variant",
                "CREATE TABLE Variant (VariantID INTEGER, BrushSize REAL, BrushThickness REAL, BrushSizeEffector BLOB, BrushPatternImageArray TEXT, BrushRotationEffector INTEGER, BrushFlow REAL, Opacity INTEGER, BrushRibbon INTEGER, BrushUseWaterEdge INTEGER)",
                3,
            ),
            table(
                "MaterialFile",
                "CREATE TABLE MaterialFile(OriginalPath TEXT, FileData BLOB)",
                4,
            ),
        ],
    );
    leaf(
        &mut bytes[1024..2048],
        0,
        &[entry(1, vec![string("合成工具"), number(2), number(3)])],
    );
    let mut effect = vec![0; 44];
    effect[3] = 44;
    effect[11] = 16;
    effect[15] = 25;
    leaf(
        &mut bytes[2048..3072],
        0,
        &[entry(
            1,
            vec![
                number(3),
                number(41),
                number(80),
                blob(&effect),
                string("tip"),
                number(32),
                number(65),
                number(87),
                number(u8::from(ribbon)),
                number(1),
            ],
        )],
    );
    let image = alpha_image(&[21, 64580, 201]);
    leaf(
        &mut bytes[3072..],
        0,
        &[entry(1, vec![string("materials/tip"), blob(&image)])],
    );
    bytes
}

#[test]
fn sut_regular_tables_are_decoded_without_opening_a_database() {
    let p = crate::import("demo.sut", &synthetic()).unwrap().remove(0);
    assert_eq!(p.name, "合成工具");
    let b = &p.brush;
    assert_eq!(b.size, 41.0);
    assert_eq!(b.flow, 0.65);
    assert_eq!(b.controls.wet_edges, Some(mousedraw_ink::WetEdges {
        strength: 0.65, width: 0.12,
    }));
    assert_eq!(b.ratio, 0.8);
    assert_eq!(b.minimum_size, 0.25);
    assert!(b.pressure_size && b.follow_azimuth);
    assert_eq!(b.tip.as_ref().unwrap().coverage(), &[21, 64580, 201]);
}

#[test]
fn sut_ribbon_uses_intrinsic_image_aspect_and_thickness_for_length() {
    let p = crate::import("generated.sut", &synthetic_tool(true)).unwrap().remove(0);
    let b = &p.brush;
    assert!(b.has_ribbon());
    let r = b.controls.ribbon.as_ref().unwrap();
    assert!(r.stable_width);
    assert_eq!(r.aspect, vec![1. / 3.]);
    assert_eq!(r.scale, 0.8);
    assert_eq!(b.ratio, 1.);
    assert_eq!(b.tip_at(0).unwrap().coverage(), &[21,64580,201]);
}

#[test]
fn mixed_group_skips_an_unreadable_item_without_searching_external_paths() {
    let group = zip(&[("bad.sut", b"unknown"), ("folder/valid.sut", &synthetic())]);
    let result = crate::import("test.sutg", &group).unwrap();
    assert_eq!(result.len(), 1);
    assert!(result[0].warnings.iter().any(|w| w.contains("跳过")));
}

#[test]
fn reject_virtual_schema_unknown_chunks_and_page_cycles() {
    let mut db = synthetic();
    let p = db.windows(12).position(|v| v == b"CREATE TABLE").unwrap();
    db[p..p + 12].copy_from_slice(b"CREATE VIRT ");
    assert!(crate::import("x.sut", &db).is_err());
    let mut db = synthetic();
    db[1024] = 5;
    db[1027..1029].fill(0);
    db[1032..1036].copy_from_slice(&2u32.to_be_bytes());
    assert!(crate::import("x.sut", &db).is_err());
    assert!(crate::import("x.tool", b"\x89C2F\r\n\x1a\n").is_err());
}

#[test]
fn sut_pressure_graph_uses_an_upward_y_axis() {
    let mut raw = vec![0_u8; 44];
    for n in [12_u32, 3, 16] {
        raw.extend(n.to_be_bytes());
    }
    for n in [0.0_f64, 0.0, 0.4, 0.7, 1.0, 1.0] {
        raw.extend(n.to_be_bytes());
    }
    let result = curve(&raw, 44, 0.1).unwrap();
    assert!((result.sample(0.4) - 0.73).abs() < 1e-5);
    raw[48..52].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(curve(&raw, 44, 0.1).is_err());
}

fn put(bytes: &mut [u8], offset: usize, value: usize) {
    bytes[offset..offset + 4].copy_from_slice(&(value as u32).to_be_bytes());
}

fn sensors(bits: usize, pressure: usize, tilt: usize, speed: usize, floor: usize) -> Vec<u8> {
    let mut bytes = vec![0;44];
    for (offset, value) in [(0,44),(8,bits),(12,pressure),(16,tilt),(20,speed),(24,floor)] {
        put(&mut bytes,offset,value);
    }
    bytes
}

fn fixture(params: Vec<(&str, Value)>) -> Vec<u8> {
    // Replace only the synthetic Variant table, keeping the same Node
    // and three-word monochrome image in the two other ordinary leaf pages.
    let mut data = synthetic();
    let mut fields = vec![number(3), number(16)];
    let mut sql = "CREATE TABLE Variant(VariantID INTEGER, BrushSize INTEGER".to_owned();
    for (name, value) in params {
        sql.push_str(&format!(", {name} BLOB"));
        fields.push(value);
    }
    sql.push(')');
    data[100..1024].fill(0);
    leaf(&mut data[..1024],100,&[
        table("Node","CREATE TABLE Node(NodeName TEXT, NodeVariantId INTEGER, NodeInitVariantID INTEGER)",2),
        table("Variant",&sql,3),
        table("MaterialFile","CREATE TABLE MaterialFile(OriginalPath TEXT, FileData BLOB)",4),
    ]);
    data[2048..3072].fill(0);
    leaf(&mut data[2048..3072],0,&[entry(1, fields)]);
    data
}

struct Line([Color;48]);

impl Surface for Line {
    fn size(&self) -> [u32;2] { [48,1] }
    fn row(&self,x:u32,y:u32)->&[Color] {
        assert_eq!(y,0);
        &self.0[x as usize..]
    }
    fn row_mut(&mut self,x:u32,y:u32)->&mut [Color] {
        assert_eq!(y,0);
        &mut self.0[x as usize..]
    }
}

#[test]
fn sut_and_sutg_channels_drive_distinct_ink_and_spacing_at_both_depths() {
    let raw = fixture(vec![
        ("BrushInterval",number(25)),
        ("BrushIntervalEffector",blob(&sensors(32,0,0,0,100))),
        ("BrushFlowEffector",blob(&sensors(16,0,0,0,100))),
        ("BrushOpacityEffector",blob(&sensors(16,50,0,0,100))),
        ("BrushThicknessEffector",blob(&sensors(32,0,0,0,100))),
        ("BrushRotationEffector",number(16)),
    ]);
    let b = crate::import("sample.sut", &raw).unwrap().remove(0).brush;
    let group = zip(&[("a.sut",&raw)]);
    assert_eq!(crate::import("sample.sutg",&group).unwrap()[0].brush,b);
    assert!(!b.pressure_opacity && !b.tilt);
    assert_eq!(b.controls.angle,InputSource::Pressure);
    assert_eq!(b.controls.angle_range,2.*PI);
    assert!(b.dynamics.flow.0.is_empty());
    assert_eq!(b.controls.spacing[0].source,InputSource::Tilt);
    for sixteen in [false,true] {
        let pen = b.clone().for_precision(sixteen);
        let mut field = Line([[0;4];48]);
        let mut sampler = PreviewSampler::new(pen.clone(),Tool::Brush,[65535;4],2,field.size());
        let mut stroke = Stroke::new(pen,Tool::Brush,[65535;4],2);
        for (i,expected) in [24576,36864].into_iter().enumerate() {
            let p = InkPoint { tilt_x:b.max_tilt * 0.5,
                ..InkPoint::new(20.5 + 2. * i as f32, 0.5, 0.5, i as u64 * 4000) };
            let mut preview = Vec::new();
            sampler.push_into(p,&mut preview);
            let dabs = stroke.push(p,&mut field);
            assert_eq!(preview,dabs);
            assert_eq!(dabs.len(),1);
            let d = dabs[0];
            assert_eq!((d.radius,d.ratio,d.angle,d.flow,d.ceiling),(8.,0.5,PI,0.5,0.75));
            assert_eq!(field.0[21][3],expected);
        }
    }
}

#[test]
fn invalid_offsets_preserve_other_sensor_graphs_and_their_minima() {
    let mut bytes = sensors(240,25,50,10,75);
    put(&mut bytes,32,u32::MAX as usize);
    put(&mut bytes,36,44);
    for value in [12_u32,4,16] { bytes.extend(value.to_be_bytes()); }
    for value in [0_f64,0.,0.5,0.25,0.5,0.75,1.,1.] { bytes.extend(value.to_be_bytes()); }
    let raw = fixture(vec![
        ("BrushSizeEffector",blob(&bytes)),
        ("BrushOpacityEffector",blob(&[1,2,3])),
        ("BrushFlowEffector",blob(&sensors(128,0,0,0,40))),
    ]);
    let preset = crate::import("multi.sut",&raw).unwrap().remove(0);
    assert!(preset.warnings.iter().any(|s|s.contains("线性响应")));
    let b = preset.brush;
    assert!(!b.pressure_size && !b.tilt && b.controls.opacity.is_empty());
    assert_eq!(b.controls.size.len(),3);
    let main = &b.controls.size[0];
    assert_eq!((main.source,main.minimum,main.jitter),(InputSource::Pressure,0.25,0.25));
    assert_eq!(main.curve.sample(0.5),0.5);
    let tilt = &b.controls.size[1];
    assert_eq!((tilt.source,tilt.minimum,tilt.jitter),(InputSource::Tilt,0.5,0.));
    let speed = &b.controls.size[2];
    assert_eq!((speed.source,speed.minimum,speed.jitter),(InputSource::Speed,0.1,0.));
    assert_eq!(speed.curve.sample(0.5),0.25);
    assert!(speed.curve.sample(0.5001)>0.74);
    assert_eq!(b.controls.flow[0].source,InputSource::Off);
    assert_eq!(b.controls.flow[0].jitter,0.6);
    assert_eq!(b.flow_jitter,0.);
    assert!(!b.supports_ink6());
}

#[test]
fn sut_spray_and_secondary_channels_have_independent_amounts() {
    let raw = fixture(vec![
        ("BrushUseSpray",number(1)),("BrushSpraySize",number(4)),
        ("BrushSprayDensity",number(8)),("BrushSprayDensityEffector",blob(&sensors(16,0,0,0,100))),
        ("BrushSpraySizeEffector",blob(&sensors(32,0,50,0,100))),
        ("DualUseBrush",number(1)),("DualSize",number(8)),("DualInterval",number(55)),
        ("DualFlow",number(75)),("DualRotationEffector",number(64)),
        ("DualUseSpray",number(1)),("DualSprayDensity",number(6)),
        ("DualSizeEffector",blob(&sensors(16,25,0,0,100))),
    ]);
    let b = crate::import("particles.sut",&raw).unwrap().remove(0).brush;
    assert_eq!((b.size,b.scatter,b.count),(4.,2.,8));
    assert!(b.independent_dual());
    let secondary = b.dual.as_ref().unwrap();
    assert_eq!((secondary.strength,secondary.scale),(1.,0.5));
    let train = secondary.independent.as_ref().unwrap();
    assert_eq!((train.press,train.follow,train.count,train.flow,train.spacing),(false,true,6,0.75,0.55));
    assert_eq!(train.diameter[0].minimum,0.25);
    let mut line = Line([[0;4];48]);
    let mut pen = Stroke::new(b,Tool::Brush,[65535;4],8);
    let dabs = pen.push(InkPoint::new(24.5,0.5,0.5,0),&mut line);
    assert_eq!(dabs.len(),4);
    assert!(dabs.iter().all(|d|d.radius==1.));
}

#[test]
fn sheet_drivers_do_not_rewrite_samples_or_change_wet_brush_smudge_pull() {
    for moving in [false,true] {
        let flags = if moving {16} else {0};
        let raw = fixture(vec![
            ("TextureImage",string("tip")), ("TextureDensity",number(80)),
            ("TextureDensityEffector",blob(&sensors(flags,25,0,0,100))),
            ("TextureCompositeMode",number(1)), ("TextureBrightness",number(15)),
            ("TextureContrast",number(25)), ("BrushUseWaterColor",number(1)),
            ("ColorStretch",number(84)), ("BrushChangeStrokeColor",number(1)),
        ]);
        let p = crate::import("paper.sut",&raw).unwrap().remove(0);
        let b = p.for_tool(Tool::Brush);
        assert_eq!(b.texture.as_ref().unwrap().coverage(), &[21,64580,201]);
        assert_eq!(b.drag,0.84);
        let smudge = p.for_tool(Tool::Smudge);
        assert_eq!((smudge.drag,smudge.smudge_strength),(0.5,0.55));
        assert!(!b.color_per_tip);
        let recipe = b.controls.paper_recipe.as_ref().unwrap();
        assert_eq!((recipe.invert,recipe.mode,recipe.brightness,recipe.contrast),
            (true,PaperBlend::Subtract,0.15,0.25));
        assert_eq!((b.paper.is_some(),recipe.per_tip,recipe.after_stroke),(!moving,moving,false));
        if moving {
            assert_eq!(recipe.depth[0].minimum,0.25);
        }
    }
}

fn named(bytes: &mut [u8], offset: usize, name: &str) {
    put(bytes, offset, name.len());
    for (index, ch) in name.encode_utf16().enumerate() {
        let begin = offset + 4 + 2 * index;
        bytes[begin..begin + 2].copy_from_slice(&ch.to_be_bytes());
    }
}

fn envelope(plain_rows: &[u8]) -> Vec<u8> {
    let mut output = b"\x89C2F\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], input: &[u8]| {
        output.extend((input.len() as u32).to_le_bytes());
        let pos = output.len();
        output.extend(kind);
        output.extend(input);
        output.extend(crc32fast::hash(&output[pos..]).to_le_bytes());
    };
    let mut ignored = vec![0; 5130];
    ignored[0] = 1;
    chunk(b"HEAD", &[]);
    chunk(b"dATA", &ignored);
    chunk(b"dATA", &[&[0_u8, 0][..], plain_rows].concat());
    chunk(b"TAIL", &[]);
    output
}

#[test]
fn tool_keeps_only_declared_plain_records_and_checks_chunk_integrity() {
    let mut db = vec![0; 7 * 4096 - 5120];
    db[128..144].copy_from_slice(b"SQLite format 3\0");
    db[144..146].copy_from_slice(&4096u16.to_be_bytes());
    put(&mut db, 128 + 28, 4);
    put(&mut db, 3068, 4);
    let png = alpha_image(&[0, 1212, 55000]);
    leaf(
        &mut db[3072..7168],
        0,
        &[entry(
            1,
            vec![
                number(0),
                number(0),
                string("plain/tip"),
                number(0),
                number(0),
                blob(&png),
                number(0),
                number(0),
            ],
        )],
    );
    let mut chain = vec![0; 4092 * 4];
    let start = 128 + 4096 - 3068;
    leaf(
        &mut chain[start..start + 4096],
        0,
        &[
            table(
                "Node",
                "CREATE TABLE Node(NodeName TEXT, NodeVariantId INTEGER)",
                3,
            ),
            table(
                "Variant",
                "CREATE TABLE Variant(VariantID INTEGER, BrushSize INTEGER, BrushPatternImageArray TEXT, BrushFlowEffector BLOB, BrushOpacityEffector BLOB)",
                4,
            ),
        ],
    );
    leaf(
        &mut chain[start + 4096..start + 8192],
        0,
        &[entry(1, vec![string("工具页"), number(5)])],
    );
    leaf(
        &mut chain[start + 8192..start + 12288],
        0,
        &[entry(1, vec![number(5), number(60), string("plain/tip"),
            blob(&sensors(16,20,0,0,100)), blob(&sensors(32,0,55,0,100))])],
    );
    for i in 0..4 {
        let offset = 7168 + i * 4096;
        put(&mut db, offset, if i == 3 { 0 } else { i + 5 });
        db[offset + 4..offset + 4096].copy_from_slice(&chain[i * 4092..(i + 1) * 4092]);
    }
    let mut file = envelope(&db);
    let preset = crate::import("archive.tool", &file).unwrap().remove(0);
    assert_eq!(preset.name, "工具页");
    assert_eq!(preset.brush.size, 60.0);
    assert_eq!(preset.brush.controls.flow[0].minimum,0.2);
    assert_eq!(preset.brush.controls.opacity[0].source,InputSource::Tilt);
    assert_eq!(preset.brush.controls.opacity[0].minimum,0.55);
    assert_eq!(preset.brush.tip.unwrap().coverage(), &[0, 1212, 55000]);
    let last = file.len() - 17;
    file[last] ^= 1;
    assert!(crate::import("archive.tool", &file).is_err());
}

fn generated_layer(plane: &[u8], layout: [usize; 3]) -> (Vec<u8>, Vec<u8>) {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(plane).unwrap();
    let bytes = encoder.finish().unwrap();
    let length = 112 + bytes.len();
    let mut tile = vec![0; length];
    put(&mut tile, 0, length);
    named(&mut tile, 4, "BlockDataBeginChunk");
    named(&mut tile, length - 38, "BlockDataEndChunk");
    for (offset, value) in [
        (50, plane.len()),
        (54, 256),
        (58, 256),
        (62, 1),
        (66, bytes.len() + 4),
    ] {
        put(&mut tile, offset, value);
    }
    tile[70..74].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    tile[74..74 + bytes.len()].copy_from_slice(&bytes);
    let mut attrs = vec![0; 198];
    for (offset, value) in [
        (0, 16),
        (4, 102),
        (8, 42),
        (12, 38),
        (38, 3),
        (42, 1),
        (46, 1),
        (50, 1),
        (54, layout[0]),
        (62, layout[1]),
        (66, layout[2]),
        (186, 1),
        (194, length),
    ] {
        put(&mut attrs, offset, value);
    }
    named(&mut attrs, 16, "Parameter");
    named(&mut attrs, 118, "InitColor");
    named(&mut attrs, 160, "BlockSize");
    (attrs, tile)
}

fn single_layer(attrs: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut plain = vec![0; 7168];
    leaf(
        &mut plain[3072..],
        0,
        &[entry(
            1,
            vec![
                number(0),
                number(0),
                number(0),
                number(1),
                blob(attrs),
                blob(bytes),
            ],
        )],
    );
    envelope(&plain)
}

fn decoded_layer(attrs: &[u8], bytes: &[u8]) -> Parse<Texture> {
    let source = Asset::read("test", &single_layer(attrs, bytes)).unwrap();
    source.mask(Use::Head, false, &mut Budget::default())
}

#[test]
fn layer_image_preserves_monochrome_color_and_translucency() {
    let mut plane = vec![0; 327680];
    plane[..3].copy_from_slice(&[200, 0, 255]);
    plane[65536..65540].copy_from_slice(&[7, 7, 7, 0]);
    let (attrs, tile) = generated_layer(&plane, [33, 4, 5]);
    let mut bytes = single_layer(&attrs, &tile);
    let image = crate::layer_image(&bytes, 8 * MIB).unwrap();
    assert_eq!((image.width(), image.height()), (3, 1));
    assert_eq!(image.rgb().unwrap()[0], [7 * 257; 3]);
    assert_eq!(image.coverage(), [200 * 257, 0, 65535]);
    assert!(crate::layer_image(&bytes, bytes.len()).is_err());
    assert!(crate::layer_image(&bytes[..bytes.len() - 1], 8 * MIB).is_err());
    bytes[0] ^= 1;
    assert!(crate::layer_image(&bytes, 8 * MIB).is_err());
}

#[test]
fn layer_image_preserves_mask_opacity() {
    let mut plane = vec![0; 65536];
    plane[..3].copy_from_slice(&[22, 0, 255]);
    let (attrs, tile) = generated_layer(&plane, [1, 0, 1]);
    let image = crate::layer_image(&single_layer(&attrs, &tile), 8 * MIB).unwrap();
    assert_eq!(image.coverage(), [22 * 257, 0, 65535]);
}

#[test]
fn embedded_layer_tiles_keep_source_alpha_and_reject_wrong_lengths() {
    let mut plane = vec![0; 65536];
    plane[..3].copy_from_slice(&[17, 0, 255]);
    let (attrs, mut tile) = generated_layer(&plane, [1, 0, 1]);
    assert_eq!(
        decoded_layer(&attrs, &tile).unwrap().coverage(),
        &[4369, 0, 65535]
    );
    put(&mut tile, 50, 65535);
    assert!(decoded_layer(&attrs, &tile).is_err());
}

#[test]
fn embedded_csp_tip_keeps_chroma_or_black_and_white_detail() {
    let mut plane = vec![0; 327680];
    plane[..3].copy_from_slice(&[200, 0, 255]);
    plane[65536..65540].copy_from_slice(&[3, 2, 199, 0]);
    let (attrs, tile) = generated_layer(&plane, [33, 4, 5]);
    let texture = decoded_layer(&attrs, &tile).unwrap();
    assert_eq!(texture.coverage(), [200 * 257, 0, 65535]);
    assert_eq!(texture.rgb().unwrap()[0], [199 * 257, 2 * 257, 3 * 257]);
    let mut mono = vec![0; 16384];
    mono[0] = 0xe0;
    mono[8192] = 0x40;
    let (attrs, tile) = generated_layer(&mono, [17, 1, 1]);
    let texture = decoded_layer(&attrs, &tile).unwrap();
    assert_eq!(texture.rgb().unwrap(), [[0; 3], [65535; 3], [0; 3]]);
}
