"""Pre-commit and CI guard. Only reviewable public source is permitted."""
import pathlib
import re
import subprocess
import sys


def git(*args):
    return subprocess.check_output(["git", *args])


def approved(path):
    if path in {".gitignore", ".gitattributes", "Cargo.toml", "Cargo.lock",
                "README.md", "CONTRIBUTING.md", "rust-toolchain.toml"}:
        return True
    return re.fullmatch(
        r"(?:\.github/workflows/[\w-]+\.yml|docs/[\w-]+\.(?:md|tsv)|"
        r"tools/[\w-]+\.(?:py|sh|ps1|iss)|"
        r"crates/(?:[\w-]+/)+(?:Cargo\.toml|[\w-]+\.(?:rs|h|cpp|hpp|ispc|wgsl))|"
        r"android/(?:[\w-]+/)*(?:[\w.-]+\.(?:java|xml|gradle|kts)|gradle\.properties))",
        path, re.ASCII) is not None


private = re.compile(
    r"(?i)(?:^|/)(?:private|assets|keys|fixtures|target|vendor|node_modules|\.tmp|\.gradle|build|out)(?:/|$)"
    r"|(?:^|/)[^/]*(?:prbr-data|credential[s]?\.json|\.local\.|\.keystore|\.jks|\.env\b)")
sensitive = re.compile(
    r"(?i)-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----|"
    r"\b(?:gh[pousr]_|github_pat_|sk-[a-z0-9]{2})[\w-]{20,}|"
    r"(?:password|storePassword|keyPassword|api[_-]?key|authorization|token)\s*[:=]\s*['\"](?:Bearer )?[\w/.+=-]{18,}|"
    r"data:(?:image|application)/[\w+.-]+;base64,[a-z0-9+/=]{60,}|"
    r"\b[a-z]:[\\/](?:Users|MouseDraw|CodexData)[\\/]|"
    r"(?:[a-z0-9+/]{180,}={0,2})")

issues = []
paths = []
for entry in git("ls-files", "-sz").split(b"\0"):
    if not entry:
        continue
    meta, filename = entry.split(b"\t", 1)
    mode, obj, stage = meta.decode("ascii").split()
    path = filename.decode("utf8")
    if mode not in {"100644", "100755"} or stage != "0" or not approved(path) or private.search(path):
        issues.append((path, "unapproved path / file type"))
        continue
    paths.append((path, obj))
with subprocess.Popen(["git", "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as reader:
  for path, obj in paths:
    reader.stdin.write(obj.encode("ascii") + b"\n")
    reader.stdin.flush()
    name, kind, size = reader.stdout.readline().split()
    if kind != b"blob" or name.decode() != obj or int(size) > 768 * 1024:
        issues.append((path, "oversize"))
        reader.kill()
        break
    payload = reader.stdout.read(int(size))
    if reader.stdout.read(1) != b"\n":
        raise RuntimeError("incomplete git object")
    try:
        data = payload.decode("utf8")
    except UnicodeDecodeError:
        issues.append((path, "binary file"))
        continue
    if "\0" in data or sensitive.search(data):
        issues.append((path, "possible private or encoded data"))
  reader.stdin.close()
for path, reason in issues:
    print(f"Blocked {path} ({reason})", file=sys.stderr)
if issues:
    sys.exit(1)
print("Source-only index verified.")
