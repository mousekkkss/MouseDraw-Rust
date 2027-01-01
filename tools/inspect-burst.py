"""Isolate which desktop render commands trigger the hosted WARP exception."""
from pathlib import Path
import os

if (os.environ.get("GITHUB_ACTIONS") != "true" or
        os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or
        os.environ.get("PREVIEW_BUILD") != "workspace" or os.name != "nt"):
    raise SystemExit("Requires an isolated Windows Actions checkout")


def change(file, at, target):
    path = Path("crates/studio/src") / file
    body = path.read_text(encoding="utf-8")
    assert body.count(at) == 1
    path.write_text(body.replace(at, target), encoding="utf-8")


mode = os.environ["HOSTED_CONFIG"]
assert mode in ("compose", "overlay", "ordered", "simple", "clipped", "liquid", "present", "deposit", "unbound", "unit", "sweep", "taps")
if mode in ("compose", "simple"):
    change("lib.rs", "self.desk.gpu_enabled = target.gpu.composite;",
           "self.desk.gpu_enabled = false;")
if mode in ("overlay", "simple"):
    change("paint.rs", "if doc.edit_mask || doc.selection.is_some() || layer.parent.is_some() {",
           "if true {")
if mode == "ordered":
    change("gpu.rs", "self.submissions = self.submissions.wrapping_add(1);",
           "let _ = self.device.poll(wgpu::Maintain::Wait); self.submissions = self.submissions.wrapping_add(1);")

shader = "../../preview/src/dabs/gpu.rs"
if mode == "clipped":
    change("paint.rs", "if wet || (lut.is_none() && trail.baseline.is_some()) {", "if wet {")
if mode == "liquid":
    change("paint.rs", "} else if brush.continuous(trail.spec.tool) {",
           "} else if brush.continuous(trail.spec.tool) { continue;")
if mode == "present":
    change(shader, "pass.draw(0..4, 0..1);", "if false { pass.draw(0..4, 0..1); }")
if mode == "deposit":
    change(shader, "if let Some(s) = substrate.filter(|s| s.mode == DRAG) {",
           "if false {} else if let Some(s) = substrate.filter(|s| s.mode == DRAG) {")

liquid = "../../preview/src/dabs/liquid.wgsl"
if mode == "unbound":
    change(shader, "pass.set_pipeline(&state.programs.liquid);\n            pass.set_bind_group(2, &source.bind, &[]);",
           "pass.set_pipeline(&state.programs.liquid); let _ = source;")
    change(shader, "pass.set_bind_group(1, &slot.paint.bind, &[]);",
           "pass.set_bind_group(1, &slot.paint.bind, &[]); if self.substrate.is_some() { pass.set_bind_group(2, &slot.source.as_ref().unwrap().bind, &[]); }")
if mode == "unit":
    change(liquid, "if ink>1u {", "if false {")
if mode in ("sweep", "taps"):
    change(liquid, "    let a=project_cell(p,block);\n    if all(t==vec2f(0.0)){return a;}\n    let b=project_cell(p+vec2i(1,0),block);\n    let c=project_cell(p+vec2i(0,1),block);\n    let d=project_cell(p+vec2i(1,1),block);\n    return between(between(a,b,t.x),between(c,d,t.x),t.y);", "    // Keep a single call site for projection. Each site includes the full\n    // blend program after shader translation. Tap order and interpolation\n    // stay identical, including the one-sample shortcut at a texel centre.\n    let count=select(4,1,all(t==vec2f(0.0)));\n    var taps:array<Contact,4>;\n    for(var i=0;i<count;i++) {\n        let offset=vec2i(i & 1,i >> 1u);\n        taps[i]=project_cell(p+offset,block);\n    }\n    if count==1 {return taps[0];}\n    return between(between(taps[0],taps[1],t.x),between(taps[2],taps[3],t.x),t.y);")
if mode == "taps":
    change(liquid, "if block<=stride {return contact_at(min(start,stop));}", "")
