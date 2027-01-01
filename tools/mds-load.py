"""Time full project verification with the same two builds reading both generated files."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

from layered import prepare


BASE = "a7af58f50608ca75af865af7396d6cfea9b70593"
TEST = "tests::load_profile::synthetic_open_stages"


def measure(binary, work, tier, mode):
    env = dict(os.environ, MALLOC_ARENA_MAX="2", MD_TEST_TIER=str(tier),
               MD_TEST_REOPEN="1", MD_TEST_MDS_PEER=mode)
    with tempfile.TemporaryFile() as fp:
        with subprocess.Popen([binary, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                              cwd=work, env=env, stdout=fp, stderr=subprocess.STDOUT) as job:
            _, status, usage = os.wait4(job.pid, 0)
            job.returncode = os.waitstatus_to_exitcode(status)
        fp.seek(0)
        output = fp.read().decode()
    if job.returncode or "test result: ok. 1 passed" not in output:
        raise RuntimeError(output[-1500:])
    rows = [json.loads(s.splitlines()[0]) for s in output.split("mds_open_profile ")[1:]]
    assert [r["generation"] for r in rows] == ([1, 2] if mode == "write" else [2])
    timing = {}
    if mode == "write":
        a, b = output.split("mds_save_us ", 1)[1].splitlines()[0].split()
        timing.update(initial_us=int(a), update_us=int(b))
    for row in rows:
        assert sum(c["verified"] + c["reused"] for c in row["profile"]["codecs"]) == row["pages"]
        row.update(reader=binary.name, writer=work.name, peak_kib=usage.ru_maxrss, mode=mode, **timing)
        print("mds_checked", json.dumps(row, separators=(",", ":")), flush=True)


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    src = Path("crates/mds/src/tests/load_profile.rs")
    subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        other = root / "before"
        subprocess.run(["git", "worktree", "add", "--detach", other, BASE], check=True)
        try:
            (other / src).write_bytes(src.read_bytes())
            prepare(other, root / "prior", "mds")
            prepare(Path.cwd(), root / "current", "mds")
            for writer in ("prior", "current"):
                folder = root / "files" / writer
                folder.mkdir(parents=True)
                measure(root / writer, folder, 512, "write")
            for tier in (512, 4096):
                for writer in ("prior", "current"):
                    for reader in ("prior", "current", "current", "prior", "current", "prior"):
                        measure(root / reader, root / "files" / writer, tier, "read")
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", other], check=True)


if __name__ == "__main__":
    main()
