"""Check every RGBA16 value and record independent peak RSS for texture input."""
from itertools import product
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from layered import prepare

BASE = "b8f61d7c2c22dda3f24ee8f44403c75e028a02a4"
TEST = "texture::plane_bench::texture_plane_ingest"


def run(binary, rev, seq, mode, edge):
    env = dict(os.environ, MD_TEXTURE_KIND=mode, MD_TEXTURE_EDGE=str(edge),
               MALLOC_ARENA_MAX="2")
    result = subprocess.run([binary, TEST, "--ignored", "--exact", "--nocapture",
                             "--test-threads=1"], stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, env=env)
    if result.returncode or "test result: ok. 1 passed" not in result.stdout:
        raise RuntimeError(result.stdout[-2000:])
    stats = re.findall(r"plane_ingest kind=\w+ edge=\d+ us=\d+ before_kib=Some\(\d+\) "
                       r"after_kib=Some\(\d+\) peak_kib=Some\(\d+\)", result.stdout)
    assert len(stats) == 1 and f"kind={mode} edge={edge} " in stats[0]
    print("texture_source", rev, seq, stats[0], flush=True)


def main():
    packed = "--owned-pair" in sys.argv
    base = "06c9784defaa0ac45c213dce7568b5a9d2842451" if packed else BASE
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        order = ["current"]
        if packed or "--compare" in sys.argv:
            old = folder / "old"
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, base], check=True)
            try:
                bench = Path("crates/ink/src/texture/plane_bench.rs")
                shutil.copyfile(bench, old / bench)
                if not packed:
                    with (old / "crates/ink/src/texture.rs").open("a") as module:
                        module.write("\n#[cfg(test)]\nmod plane_bench;\n")
                prepare(old, folder / "prior", "ink")
            finally:
                subprocess.run(["git", "worktree", "remove", "--force", old], check=True)
            order = ["prior", "current", "current", "prior", "current", "prior"]
        if packed:
            order = ["prior", "current", "current", "prior", "current", "prior", "prior", "current"]
        prepare(Path.cwd(), folder / "current", "ink")
        for seq, rev in enumerate(order):
            for mode, edge in product(["mono", "owned", "color"], [256, 1024, 2048, 4096]):
                run(folder / rev, rev, seq, mode, edge)


if __name__ == "__main__":
    main()
