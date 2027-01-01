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
assert mode in ("compose", "overlay", "ordered", "simple", "clipped", "liquid", "present", "deposit")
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
