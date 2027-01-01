use super::*;
use crate::brushes::scratch::binding_example;
use serde_json::json;

fn source(dir: &Path) -> (Catalogue, Brush) {
    let data = serde_json::to_vec(&json!({
        "format":"MouseDrawBrush/1","brush":{
            "display-name":"合成来源",
            "head-properties":{"spacing":0.18,"flow":0.75,"softness":0.2,"angle":0.2},
            "stroke-properties":{"paint-size":14.,"erase-size":32.,"erase-opacity":0.75,"blend-size":24.},
            "source-properties":{"head":"head_copic_flat","stroke texture":"texture_11",
                "head - profile":[0.,1.,0.5,0.3,1.,0.]},
            "texture-properties":{"style":1,"pressure":0.25},
            "dynamics-properties":{"pressure - effects size":true,
                "pressure profile - size":[0.,1.,0.5,0.35,1.,0.]},
            "blend-properties":{"mix-wet":true,"mix-in dilution":0.5,"mix-in":0.125,"smudge-amount":0.75}
        }
    })).unwrap();
    let mut c = Catalogue::new(Path::new(""));
    let item = unpack(dir, "sample.mdbrush", &data, true).unwrap().remove(0);
    let id = item.key.clone();
    c.items.push(item);
    let b = c.choose(&id, Tool::Brush).unwrap();
    c.binding = Binding { source: id, name: "合成副本".into(), ..Binding::default() };
    (c,b)
}

fn donor(c: &mut Catalogue, index: usize, words: [u16;4]) -> Choice {
    let key = format!("{}-{index}", "a".repeat(64));
    let b = Brush { tip: Texture::new(2,2,words.to_vec()), ..Default::default() };
    c.items.push(Item { key:key.clone(), preset:raw_preset("相同名称", b), original:None });
    Choice { key, plane:Plane::Tip }
}

#[test]
fn sampled_copy_reopens_with_both_previews_without_donors_or_source_edits() {
    let dir = tempfile::tempdir().unwrap();
    let (mut c, mut live) = source(dir.path());
    let id = c.binding.source.clone();
    let original = c.items.iter().find(|i|i.key == id).unwrap().clone();
    let path = original.original.as_ref().unwrap();
    let bytes = fs::read(path).unwrap();
    let sheet = [43355,54321,19665,65535];
    let tip = [0,0,4653,65535];
    let _decoy = donor(&mut c,0,[65535;4]);
    let head = donor(&mut c,1,tip);
    let paper = donor(&mut c,2,sheet);
    c.binding.head = Some(head.clone());
    c.binding.paper = Some(paper.clone());
    live.size = 19.5;
    c.remember(Tool::Brush, &live);
    let copy = c.bound_copy(&live).unwrap();
    assert_eq!(copy.brush.tip.as_ref().unwrap().coverage(),tip);
    assert_eq!(copy.brush.texture.as_ref().unwrap().coverage(),sheet);
    assert_eq!(copy.brush.size,live.size);
    assert_eq!(copy.brush.ratio,live.ratio);
    assert_eq!(copy.brush.angle,live.angle);
    assert!(copy.brush.has_head_profile());
    assert_eq!(copy.brush.controls.head_profile,live.controls.head_profile);
    assert_eq!(copy.brush.controls.paper_motion,live.controls.paper_motion);
    assert_eq!(copy.brush.dynamics,live.dynamics);
    assert_eq!(copy.brush.wetness,live.wetness);
    assert_eq!(copy.prbr_tools,original.preset.prbr_tools);
    assert!(copy.warnings.iter().any(|s|s.contains("手选笔尖")));
    assert!(copy.warnings.iter().any(|s|s.contains("湿混色")));
    for tool in [Tool::Eraser,Tool::Smudge] {
        let before = original.preset.for_tool(tool);
        let after = copy.for_tool(tool);
        assert_eq!((before.size,before.opacity,before.flow,before.drag),
                   (after.size,after.opacity,after.flow,after.drag));
    }

    // Exercise the real save worker with isolated channels and a synthetic
    // directory. A completed save creates an entry without stealing focus.
    let (send, jobs) = mpsc::sync_channel(1);
    let (reply, events) = mpsc::sync_channel(3);
    c.tx.direct(send);
    c.queue_binding(copy.clone());
    let (unused,_) = mpsc::sync_channel(1);
    c.tx.direct(unused);
    worker(dir.path().to_owned(),jobs,reply,Default::default());
    let Reply::Saved(session, result) = events.try_recv().unwrap() else { panic!("save reply") };
    let stored = result.unwrap().remove(0);
    assert!(c.finish_copy(session,Ok(vec![stored.clone()])).is_none());
    assert_eq!(c.choices.active[slot(Tool::Brush)],id);
    assert_eq!(c.restore(Tool::Brush),Some(live.clone()));
    assert_eq!(fs::read(path).unwrap(),bytes);
    let saved = stored.original.as_ref().unwrap();
    let data = fs::read(saved).unwrap();
    let text = std::str::from_utf8(&data).unwrap();
    for secret in [&id, &head.key, &paper.key] { assert!(!text.contains(secret.as_str())); }
    assert!(!text.contains("相同名称"));
    let mut clean = Catalogue::new(Path::new(""));
    let loaded = unpack(saved.parent().unwrap(),saved.file_name().unwrap().to_str().unwrap(),
                        &data,false).unwrap().remove(0);
    assert_eq!(stored.key,loaded.key);
    clean.items.push(loaded);
    let mut b = clean.choose(&stored.key, Tool::Brush).unwrap();
    assert_eq!(copy.brush,b);
    let imported = clean.items.iter_mut().find(|p|p.key==stored.key).unwrap();
    imported.preset.warnings.push("合成私有注记".to_owned());
    let mut out = Vec::new();
    clean.export(Tool::Brush, &b, false, &mut out);
    let Some(Job::Export(_,saved_copy))=clean.save_next.take() else {panic!("copy missing")};
    let bytes=encode(*saved_copy).unwrap();
    assert!(!std::str::from_utf8(&bytes).unwrap().contains("合成私有注记"));
    let exported=unpack(dir.path(),"export.mdbrush",&bytes,false).unwrap().remove(0);
    assert_eq!(exported.preset.for_tool(Tool::Smudge),copy.for_tool(Tool::Smudge));
    assert_eq!(exported.preset.for_tool(Tool::Eraser),copy.for_tool(Tool::Eraser));
    assert!(exported.preset.warnings.iter().any(|s|s==WET));
    assert!(exported.preset.warnings.iter().any(|s|s==MANUAL_HEAD));
    assert!(exported.preset.warnings.iter().any(|s|s==MANUAL_PAPER));
    for sixteen in [false,true] {
        let old = binding_example(&live,sixteen);
        let preview = binding_example(&copy.brush,sixteen);
        let again = binding_example(&b,sixteen);
        assert!(old.pixels != preview.pixels);
        assert!(preview.pixels == again.pixels);
    }
    b.size = 31.;
    clean.remember(Tool::Brush,&b);
    assert_eq!(clean.restore(Tool::Brush),Some(b));
}

#[test]
fn only_explicit_binding_and_unchanged_bound_samples_retain_relevant_notices() {
    let dir=tempfile::tempdir().unwrap();
    let (mut c,b)=source(dir.path());
    let id=c.binding.source.clone();
    let p=&mut c.items.iter_mut().find(|p|p.key==id).unwrap().preset;
    p.warnings.push("笔尖覆盖曲线无效，保留原始覆盖率".into());
    p.warnings.push("合成非公开内容".into());
    assert!(c.copy_as("普通副本",b.clone(),&id,Tool::Brush).warnings.is_empty());
    let head=donor(&mut c,1,[13,23,1000,58319]);
    c.binding.head=Some(head);
    let bound=c.bound_copy(&b).unwrap();
    assert!(bound.warnings.iter().any(|m|m==WET));
    assert!(bound.warnings.iter().any(|m|m==MANUAL_HEAD));
    assert!(!bound.warnings.iter().any(|m|m.contains("非公开内容")));
    let mut changed=bound.brush.clone();
    changed.tip=Texture::new(2,2,vec![13,23,1000,58318]);
    let mut plain=raw_preset("替换为另一张图",changed);
    inherit_tool_metadata(&mut plain,&bound);
    assert!(plain.warnings.is_empty());
    let mut same=raw_preset("保留同一张图",bound.brush.clone());
    same.brush.wet_alpha=false;
    inherit_tool_metadata(&mut same,&bound);
    assert!(same.warnings.iter().any(|m|m==MANUAL_HEAD));
    assert!(!same.warnings.iter().any(|m|m==WET));
}

#[test]
fn binding_requires_the_exact_available_slot_and_source_even_for_legacy_backups() {
    let dir = tempfile::tempdir().unwrap();
    let (mut c,b) = source(dir.path());
    let id = c.binding.source.clone();
    c.items.iter_mut().find(|p|p.key==id).unwrap().preset.prbr_tools=None;
    let _same_name = donor(&mut c,0,[1;4]);
    let head = donor(&mut c,1,[2;4]);
    c.binding.head=Some(head.clone());
    assert_eq!(c.bound_copy(&b).unwrap().brush.tip.unwrap().coverage(),[2;4]);
    c.choices.hidden.insert(head.key.clone());
    assert!(c.bound_copy(&b).is_err());
    c.choices.hidden.remove(&head.key);
    c.items.retain(|v|v.key!=head.key);
    assert!(c.bound_copy(&b).is_err());
    let replacement = donor(&mut c,2,[3;4]);
    c.binding.head=Some(replacement.clone());
    c.choose(&replacement.key,Tool::Brush).unwrap();
    assert!(c.bound_copy(&b).is_err());
    c.choose(&id,Tool::Brush).unwrap();
    c.temporary[slot(Tool::Brush)] = Some(id);
    assert!(c.bound_copy(&b).is_err());
}

#[test]
fn old_shelf_without_diagnostics_or_tools_still_has_an_explicit_binding_entry() {
    let root = tempfile::tempdir().unwrap();
    let mut c = Catalogue::new(Path::new(""));
    let mut preset = raw_preset("旧版合成笔",Brush {
        shape:mousedraw_ink::Program::CloudCharcoal.shape(),..Default::default()
    });
    for expected in [true,false] {
        let raw = encode(preset.clone()).unwrap();
        let item = unpack(root.path(),"legacy.mdbrush",&raw,true).unwrap().remove(0);
        let id = item.key.clone();
        c.items.push(item);
        let _ = c.choose(&id,Tool::Brush).unwrap();
        assert!(c.notices(slot(Tool::Brush)).is_empty());
        assert_eq!(c.can_bind(slot(Tool::Brush)),expected);
        preset.brush.shape=mousedraw_ink::Program::Grain.shape();
    }
}

#[test]
fn procedural_or_multiframe_resources_and_ignored_colour_are_not_copied() {
    let mut b = Brush { shape:mousedraw_ink::Program::Pencil.shape(), ..Default::default() };
    b.prepare_procedural();
    assert!(b.tip.as_ref().unwrap().is_generated());
    let mut p = Item { key:"x".into(),preset:raw_preset("合成",b),original:None };
    assert!(resource(&p,Plane::Tip,Plane::Tip).is_none());
    p.preset.brush.tip = Texture::colored(1,1,vec![[1,2,3,65535]]);
    assert!(resource(&p,Plane::Tip,Plane::Tip).is_some());
    assert!(resource(&p,Plane::Tip,Plane::Paper).is_none());
    p.preset.brush.texture = Texture::new(1,1,vec![1456]);
    assert!(resource(&p,Plane::Paper,Plane::Paper).is_some());
    assert!(resource(&p,Plane::Paper,Plane::Tip).is_none());
    p.preset.brush.sequence=Some(mousedraw_ink::TipSequence {
        tips:vec![p.preset.brush.tip.clone().unwrap();2],
        mode:mousedraw_ink::SequenceMode::Cycle,repeat:1,
    });
    assert!(resource(&p,Plane::Tip,Plane::Tip).is_none());
}
