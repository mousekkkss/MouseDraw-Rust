"""Same executable and input, only the lifetime of final pages differs."""
import os
from pathlib import Path
import subprocess
import tempfile
from layered import prepare


def main():
    with tempfile.TemporaryDirectory() as tmp:
        binary = Path(tmp) / "ink.bin"
        prepare(Path.cwd(), binary, "ink")
        subprocess.run([binary, "raster::packet::retirement", "--test-threads=1"], check=True)
        subprocess.run([binary, "terminal_missing_page", "--test-threads=1"], check=True)
        for kind in ("full", "a16", "color"):
            reference = None
            for hold in (True, False, False, True, False, True):
                env = dict(os.environ, MD_TEST_TAIL_KIND=kind, MALLOC_ARENA_MAX="2")
                env.pop("MD_TEST_TAIL_HOLD", None)
                if hold:
                    env["MD_TEST_TAIL_HOLD"] = "1"
                result = subprocess.run([binary, "raster::packet::retirement::terminal_page_peak",
                                         "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env)
                if result.returncode or "test result: ok. 1 passed" not in result.stdout:
                    raise RuntimeError(result.stdout[-1200:])
                row = result.stdout.split("terminal_pages ", 1)[1].splitlines()[0]
                case, retained, initial, tail, peak, duration, digest = row.split()
                assert (case, retained) == (kind, str(hold).lower())
                assert int(initial) > 0 and (int(tail) > 0) == hold
                assert int(peak) > 0 and int(duration) > 0
                if reference is None:
                    reference = (initial, digest)
                assert reference == (initial, digest)
                print("tail_pressure", row, flush=True)


if __name__ == "__main__":
    main()
