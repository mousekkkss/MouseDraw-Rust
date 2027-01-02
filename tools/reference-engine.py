"""Build the pinned engine with the *same* synthetic foreground driver.

The standalone ABI has a separate target tree. The two engines are never
loaded in one process. This script accepts no path or arbitrary git ref.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys

BASE = "987dde0351204d3a8ed8443ccc55defd63cb4b2f"


def stage_frame_probe(prior):
    """Only insert the same measurement calls in the temporary alpha.1 tree."""
    studio = Path("crates/studio/src")
    module = studio / "paint/diagnostics/trial_frames.rs"
    shutil.copyfile(module, prior / module)
    cfg = '#[cfg(feature = "device-trial")]\n'
    mark = "crate::paint::diagnostics::trial_frames::"

    def instrument(name, replacements):
        path = studio / name
        src = path.read_text(encoding="utf-8")
        dst = (prior / path).read_text(encoding="utf-8")
        for anchor, measured in replacements:
            if dst.count(anchor) != 1 or src.count(measured) != 1:
                raise SystemExit(f"Review the alpha.1 frame probe in {name}")
            dst = dst.replace(anchor, measured)
        (prior / path).write_text(dst, encoding="utf-8")

    instrument("paint/diagnostics.rs", [
        ("mod resources;\n", "mod resources;\n" + cfg + "pub(crate) mod trial_frames;\n"),
        ("struct Session{\n", "struct Session{\n    " + cfg +
         "    frame_work: Option<Box<trial_frames::Capture>>,\n"),
        ("            stats:Matrix::default(),", "            " + cfg +
         "            frame_work: None,\n            stats:Matrix::default(),"),
        ("        frame.active|=!self.tracks.is_empty();\n",
         "        frame.active|=!self.tracks.is_empty();\n        " + cfg +
         "        if let Some(work) = &mut self.frame_work {\n"
         "            work.observe(&frame, &self.stats.lanes[0], &self.tracks);\n        }\n"),
        ("        let mut report = run.report();\n",
         "        let mut report = run.report();\n        if let Some(work) = run.frame_work.take() {\n"
         '            report["frame_work"] = work.report();\n        }\n'),
        ("            s.canvas=None;", "            " + cfg +
         "            trial_frames::arm(s.frame_work.is_some());\n            s.canvas=None;"),
    ])
    canvas = "            self.paint.diagnostics.canvas(self.projects.current.key,self.editor.revision(),self.editor.doc().active);\n"
    instrument("display.rs", [(canvas, canvas + "            " + cfg + "            " + mark +
                               "canvas(used_gpu, self.paint.backlog());\n")])
    before = "        let before =\n"
    buffers = "                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &desc);\n"
    call = "        " + cfg + "        " + mark
    instrument("gpu.rs", [
        (before, call + "begin_callbacks();\n" + before),
        (buffers, buffers + call + "end_callbacks();\n"),
        ("        self.queue\n            .submit(before.into_iter().chain(std::iter::once(encoder.finish())));\n",
         "        let commands = before.into_iter().chain(std::iter::once(encoder.finish()));\n" +
         call + "begin_submit();\n        self.queue.submit(commands);\n" +
         call + "end_submit(&self.renderer);\n"),
    ])


def main(target):
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise SystemExit("Manual public hosted trial only")
    if os.environ.get("GITHUB_EVENT_NAME") != "workflow_dispatch":
        raise SystemExit("Explicitly dispatched trial required")
    if target not in ("aarch64-linux-android", "x86_64-linux-android"):
        raise SystemExit("Unsupported ABI")
    prior = stage()
    subprocess.run(["cargo", "build", "--locked", "--release", "--features", "device-trial",
                    "--target", target, "-p", "mousedraw-android"], cwd=prior, check=True,
                   env=dict(os.environ, CARGO_TARGET_DIR=str(prior / "target")))
    out = Path("target") / target / "release" / "libmousedraw_reference.so"
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(prior / "target" / target / "release" / "libmousedraw_android.so", out)


def stage():
    prior = Path(os.environ["RUNNER_TEMP"]) / "reference-engine"
    subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
    subprocess.run(["git", "worktree", "add", "--detach", prior, BASE], check=True)
    # Only test instrumentation from the current public checkout. Adapt the
    # names of APIs missing in alpha.1, never copy production engine code.
    source = Path("crates/studio/src/trial.rs")
    harness = source.read_text(encoding="utf-8")
    for old, new in [
        ("const REFERENCE: bool = false;", "const REFERENCE: bool = true;"),
        ("mousedraw_mds::load_for_editing(", "mousedraw_mds::load_with_limit("),
        # alpha.1 has no native grouping hints. Classify the same packets,
        # count zero accepted hints, and preserve every pointer_at and the
        # original end_pointer_batch call. Do not backport a queue policy.
        ("app.begin_lift_batch(records)", "false"),
        ("app.begin_pointer_batch(records)", "false"),
    ]:
        if harness.count(old) != 1:
            raise SystemExit("Review the alpha.1 harness adapter")
        harness = harness.replace(old, new)
    (prior / source).write_text(harness, encoding="utf-8")
    for module in ("interface", "layered", "navigation", "playback", "source"):
        path = source.with_suffix("") / f"{module}.rs"
        shutil.copyfile(path, prior / path)
    stage_frame_probe(prior)
    return prior


if __name__ == "__main__":
    main(sys.argv[1])
