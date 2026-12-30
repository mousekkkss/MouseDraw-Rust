use super::*;
use crate::tests::{alpha_image, zip};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;

mod electron;

fn shelf() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format":"MouseDrawBrush/1", "brush": {"tip":"round", "name":"合成笔尖", "size":17}
    }))
    .unwrap()
}

#[test]
fn tool_history_preserves_order_and_rejects_unresolved_ids() {
    let data = json!({
        "brushes": [
            {"key":"b","value":{"id":"b", "tip":"round", "name":"同名", "category":"自建"}},
            {"id":"a", "tip":"square", "name":"同名", "size":47},
            {"id":"bad", "tip":"sample", "sample":"missing.png", "name":"损坏"}
        ],
        "localStorage": {
            "md:tools":{"eraser":{"id":"a", "tip":"square", "name":"同名", "size":120}},
            "md:recentBrushes.eraser":"[\"a\",\"b\",\"a\",\"missing\"]",
            "md:recentBrushes.smudge":["b","a"],
            "md:favoriteBrushes":["a","a","bad"],
            "unrelated": "{"
        }
    });
    let out = backup(&serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(out.presets.len(), 2);
    assert_eq!(out.presets[0].group.as_deref(), Some("自建"));
    assert_eq!(out.selected, [None, Some(1), None]);
    assert_eq!(out.recent[1], [1, 0]);
    assert_eq!(out.recent[2], [0, 1]);
    assert_eq!(out.favorites, [1]);
    assert_eq!(out.tuning[1][&1].size, 120.0);
    assert_eq!(out.presets[1].brush.size, 47.0);
    assert!(!out.warnings.is_empty());
}

#[test]
fn joins_slot_images_only_when_tokens_match() {
    let image = format!(
        "data:image/png;base64,{}",
        STANDARD.encode(alpha_image(&[33, 12001]))
    );
    let mut export = json!({
        "brushes": [],
        "localStorage":{
            "md:tipState.brush":{"token":"current", "params":{"id":"x", "name":"工具", "tip":"sample"}},
            "md:recentBrushes.brush":["x"]
        },
        "slots":{"brush":{"token":"stale","images":[image, null, null]}}
    });
    assert!(backup(&serde_json::to_vec(&export).unwrap()).is_err());
    export["slots"]["brush"]["token"] = json!("current");
    let out = backup(&serde_json::to_vec(&export).unwrap()).unwrap();
    assert_eq!(out.recent[0], [0]);
    assert_eq!(out.selected[0], Some(0));
    assert_eq!(
        out.presets[0].brush.tip.as_ref().unwrap().coverage(),
        &[33, 12001]
    );
}

#[test]
fn android_xml_copies_and_three_tool_slots_are_independent() {
    let xml = br#"<?xml version="1.0" encoding="utf-8"?>
        <map>
        <string name="custom.pens">[{&quot;id&quot;:&quot;copy&quot;,&quot;base&quot;:&quot;custom-x&quot;,&quot;name&quot;:&quot;A &amp; B&quot;}]</string>
        <string name="last0">copy</string><string name="last1">custom-x</string>
        <string name="last2">copy</string><string name="recent.pens">copy,custom-x</string>
        <float name="brush0copypx" value="37.0"/><float name="brush0copyangle" value="90"/>
        <boolean name="brush0copyp" value="true"/><string name="brush0copydyn0">[0, 1, 1, 0]</string>
        <float name="brush1custom-xpx" value="67.0"/><boolean name="brush1custom-xlower" value="true"/>
        <float name="brush1custom-xdeposit" value="0.25"/><float name="brush1custom-xmix" value="0.8"/>
        <float name="brush2copypx" value="81.0"/>
        </map>"#;
    let data = zip(&[
        ("files/native-brushes/custom-x.mdbrush", &shelf()),
        ("shared_prefs/studio.pen.xml", xml),
    ]);
    let out = backup(&data).unwrap();
    assert_eq!(out.presets[1].name, "A & B");
    assert_eq!(out.selected, [Some(1), Some(1), Some(0)]);
    assert_eq!(out.recent[2], [1, 0]);
    assert_eq!(out.tuning[0][&1].size, 37.0);
    assert_eq!(out.tuning[0][&1].angle, std::f32::consts::FRAC_PI_2);
    assert_eq!(out.tuning[0][&1].dynamics.size.0, [[0.0, 0.0], [1.0, 1.0]]);
    assert_eq!(out.tuning[1][&1].size, 81.0);
    assert!(out.tuning[2][&0].sample_lower);
    let active = &out.tuning[2][&0];
    assert_eq!((active.smudge_strength, active.smudge_flow()), (0.8, 0.25));
    assert_eq!(active.smudge_strength * active.smudge_flow(), 0.2);
}

#[test]
fn archive_shelf_resolves_only_one_relative_match_and_rejects_xml_entities() {
    let settings = json!({"md:favoriteBrushes":["shelf:old/笔刷/demo.mdbrush"]});
    let data = zip(&[
        ("project/笔刷/demo.mdbrush", &shelf()),
        ("localStorage.json", &serde_json::to_vec(&settings).unwrap()),
        (
            "studio.pen.xml",
            br#"<!DOCTYPE map [<!ENTITY alias "test">]><map/>"#,
        ),
    ]);
    let out = backup(&data).unwrap();
    assert_eq!(out.favorites, [0]);
    assert_eq!(out.presets[0].group.as_deref(), Some("工程库"));
    assert!(!out.warnings.is_empty());
    let conflicting = zip(&[
        ("project/笔刷/demo.mdbrush", &shelf()),
        ("project2/笔刷/demo.mdbrush", &shelf()),
        ("localStorage.json", &serde_json::to_vec(&settings).unwrap()),
    ]);
    assert!(backup(&conflicting).unwrap().favorites.is_empty());
}

#[test]
fn only_selected_brush_paths_are_read_and_existing_files_remain_intact() {
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("export");
    fs::create_dir_all(dir.join("笔刷")).unwrap();
    fs::write(dir.join("笔刷").join("kept.mdbrush"), shelf()).unwrap();
    fs::write(dir.join("unrelated.json"), shelf()).unwrap();
    fs::write(temp.path().join("outside.mdbrush"), shelf()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(
            temp.path().join("outside.mdbrush"),
            dir.join("link.mdbrush"),
        )
        .unwrap();
        symlink(temp.path(), dir.join("native-brushes")).unwrap();
    }
    let count = fs::read_dir(&dir).unwrap().count();
    assert_eq!(directory(&dir).unwrap().presets.len(), 1);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), count);
    assert_eq!(
        fs::read(dir.join("笔刷").join("kept.mdbrush")).unwrap(),
        shelf()
    );
    assert!(directory(Path::new(".")).is_err());
}

#[test]
fn migration_uses_a_single_budget_even_across_separate_archives() {
    let data = zip(&[("a.mdbrush", &shelf()), ("b.mdbrush", &shelf())]);
    let mut budget = Budget {
        candidates: 1,
        ..Default::default()
    };
    let source = Source::zip(&data, &mut budget).unwrap();
    assert!(matches!(
        Builder::default().load(source, &mut budget),
        Err(Problem::Limit(_))
    ));
    assert!(backup(&zip(&[("unknown.json", &shelf())])).is_err());
}

#[test]
fn explicit_wrapped_properties_and_old_smudge_strength_are_joined_by_id() {
    let payload = json!({
        "brushes":[{"id":"prbr-07","properties":{
            "display-name":"合成", "head-properties":{}, "source-properties":{},
            "dynamics-properties":{}, "stroke-properties":{"paint-size":25}
        }}],
        "localStorage":{"md:tools":{
            "smudge":{"id":"prbr-07","tip":"round","name":"活动参数","smear":{"flow":0.5}},
            "smudgePower":0.4
        }}
    });
    let out = backup(&serde_json::to_vec(&payload).unwrap()).unwrap();
    assert_eq!(out.presets.len(), 1);
    assert_eq!(out.presets[0].group.as_deref(), Some("PRBR"));
    assert_eq!(out.presets[0].brush.size, 256.0);
    let active = &out.tuning[2][&0];
    assert_eq!((active.smudge_strength, active.smudge_flow()), (0.4, 0.5));
    assert_eq!(active.smudge_strength * active.smudge_flow(), 0.2);
}

#[test]
fn matched_tip_state_owns_smear_flow_and_drag_even_with_a_stale_tools_record() {
    let mut data = json!({
        "localStorage":{
            "md:tools":{
                "smudgePower":0.8,
                "smudge":{"id":"soft", "name":"备用", "tip":"round", "smear":{"pull":0.7,"flow":0.75}}
            },
            "md:tipState.smudge":{"token":"fresh","params":{
                "id":"soft", "name":"合成涂抹", "tip":"round", "size":52, "flow":0.35,
                "painter":{"enabled":true,"pull":0.95,"tools":{"blend":{"size":18, "flow":0.5}}},
                "smear":{"pull":0.25, "flow":0.125}
            }}
        },
        "slots":{"smudge":{"token":"fresh", "images":[null,null,null]}}
    });
    for (power, strength, expected) in [
        (json!(0.8),0.8,0.1), (json!(0.),0.,0.), (Value::Null,0.55,0.06875),
    ] {
        data["localStorage"]["md:tools"]["smudgePower"] = power;
        let out = backup(&serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(out.presets[0].brush.drag, 0.95);
        let active = &out.tuning[2][&0];
        assert_eq!((active.drag, active.smudge_strength, active.smudge_flow()), (0.25, strength, 0.125));
        assert_eq!(active.smudge_strength * active.smudge_flow(), expected);
        assert_eq!((active.size, active.flow), (52., 0.35));
    }
    data["slots"]["smudge"]["token"] = json!("stale");
    data["localStorage"]["md:tools"]["smudgePower"] = json!(0.8);
    let out = backup(&serde_json::to_vec(&data).unwrap()).unwrap();
    let fallback = &out.tuning[2][&0];
    assert_eq!((fallback.drag, fallback.smudge_strength, fallback.smudge_flow()), (0.7, 0.8, 0.75));
    assert_eq!(fallback.smudge_strength * fallback.smudge_flow(), 0.6);
}
