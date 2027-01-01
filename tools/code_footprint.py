"""Account for mapped program bytes separately from live canvas allocations.

Only run this on generated executables, outside any timed/limited child.
ELF symbols are hints for attributing code, not page-residency estimates.
"""
from collections import Counter
import json
from pathlib import Path
import re
import subprocess


def measure(binary):
    def read(*args):
        return subprocess.check_output([*args, str(binary)], text=True, errors="replace")

    sections = {}
    for line in read("size", "-A").splitlines():
        words = line.split()
        if len(words) == 3 and words[0].startswith(".") and words[1].isdigit():
            sections[words[0]] = int(words[1])
    assert sections.get(".text", 0) > 0
    print("program_sections", json.dumps(dict(Counter(sections).most_common(14))))
    crates, modules, copies, definitions = (Counter() for _ in range(4))
    positions = set()
    for line in read("nm", "-S", "-C", "--defined-only").splitlines():
        words = line.split(maxsplit=3)
        if len(words) != 4 or words[2] not in ("t", "T", "w", "W"):
            continue
        addr, length, _, symbol = words
        if addr in positions:
            continue
        positions.add(addr)
        size = int(length, 16)
        # Keep only module and item identifiers. No absolute paths, host
        # names, symbol hashes, type parameters or disassembly in the log.
        names = re.search(r"(?:^|[< ])([a-zA-Z_]\w*(?:::\w+)+)", symbol)
        fields = names[1].split("::") if names else ["other"]
        if re.fullmatch(r"h[0-9a-f]{16}", fields[-1]):
            fields.pop()
        crates[fields[0]] += size
        modules["::".join(fields[:2])] += size
        key = "::".join(fields[:7])
        copies[key] += size
        definitions[key] += 1
    print("program_crates", json.dumps(dict(crates.most_common(24))))
    print("program_modules", json.dumps(dict(modules.most_common(24))))
    print("program_repeated", json.dumps([(k, definitions[k], v) for k, v in copies.most_common(24)]))


if __name__ == "__main__":
    import sys
    measure(Path(sys.argv[1]))
