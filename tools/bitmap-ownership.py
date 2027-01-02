"""Count eligible samples outside the post-trim path without timing instrumentation as production."""
from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import re
import tempfile

from layered import prepare, run


def main():
    assert os.environ["GITHUB_ACTIONS"] == "true" and __debug__
    os.environ.update(MD_TEST_SERIAL_TRUTH="1", MD_TEST_PACED_PAINT="1",
                      MD_TEST_RECOVERY_COUNTS="1", MD_TEST_BURST="1",
                      MD_TEST_SYNTHETIC_TRIM="0", MD_TEST_SHALLOW_TRACE="1")
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        bench = folder / "bench"
        prepare(Path.cwd(), bench, features="mousedraw-workset/diagnostics,heap-trace")
        cases = [(4096, bits, size) for bits in (8, 16) for size in (256, 512, 1024, 2048, 4096)]
        cases.extend([(8192, 16, 4096), (1024, 16, 4096)])
        for index, (tier, bits, size) in enumerate(cases):
            # All cases get room for the full formal working plane. No
            # synthetic trim, same 165 points and exact history oracle.
            case = (tier, 1536, 4096, 48, bits, size, 0, 0)
            output = StringIO()
            with redirect_stdout(output):
                result = run(bench, "current", case, index, folder / str(index), False)
            if not result:
                print(output.getvalue()[-2400:])
                raise RuntimeError(case)
            hits = [dict(re.findall(r"(\w+)=(\w+)", line.split("bitmap_hits ")[1]))
                    for line in output.getvalue().splitlines() if "bitmap_hits " in line]
            assert hits, case
            for kind in sorted({x["kind"] for x in hits}):
                rows = [x for x in hits if x["kind"] == kind]
                values = dict(tier=tier, bits=bits, size=size, kind=kind, packets=len(rows))
                for key in ("span", "taps", "groupable", "weights_nonzero", "mul_nonzero",
                            "mul_partial", "mul_opaque"):
                    values[key] = sum(int(x[key]) for x in rows)
                values["direct_taps"] = sum(int(x["taps"]) for x in rows if x["route"] == "direct")
                print("bitmap_usage", json.dumps(values, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
