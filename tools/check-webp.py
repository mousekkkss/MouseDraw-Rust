"""Read the eight generated fixtures using installed WebP decoders only."""

import ctypes as c
import ctypes.util
import io
import json
import os
from pathlib import Path
import sys


def check(ok, message):
    if not ok:
        raise ValueError(message)


def read_chunks(blob):
    check(blob[:4] == b"RIFF" and blob[8:12] == b"WEBP", "not a WebP container")
    check(int.from_bytes(blob[4:8], "little") == len(blob) - 8, "RIFF size")
    at = 12
    result = {}
    while at < len(blob):
        check(at + 8 <= len(blob), "truncated chunk header")
        name = blob[at:at + 4]
        count = int.from_bytes(blob[at + 4:at + 8], "little")
        at += 8
        check(name not in result and at + count <= len(blob), "invalid chunk")
        result[name] = blob[at:at + count]
        at += count
        if count % 2:
            check(blob[at:at + 1] == b"\0", "missing zero padding")
            at += 1
    return result


def libwebp():
    path = ctypes.util.find_library("webp")
    if not path:
        return None
    lib = c.CDLL(path)
    lib.WebPGetInfo.argtypes = [c.c_char_p, c.c_size_t, c.POINTER(c.c_int), c.POINTER(c.c_int)]
    lib.WebPGetInfo.restype = c.c_int
    lib.WebPDecodeRGBAInto.argtypes = [c.c_char_p, c.c_size_t, c.c_void_p, c.c_size_t, c.c_int]
    lib.WebPDecodeRGBAInto.restype = c.c_void_p

    def decode(blob, size):
        w, h = c.c_int(), c.c_int()
        check(lib.WebPGetInfo(blob, len(blob), c.byref(w), c.byref(h)), "libwebp header")
        check([w.value, h.value] == size, "libwebp dimensions")
        rgba = c.create_string_buffer(w.value * h.value * 4)
        check(lib.WebPDecodeRGBAInto(blob, len(blob), rgba, len(rgba), 4 * w.value),
              "libwebp could not decode VP8L")
        return rgba.raw

    return decode


def verify_pixels(expected, actual, decoder):
    if expected != actual:
        offset = next((i for i, (a, b) in enumerate(zip(expected, actual)) if a != b),
                      min(len(expected), len(actual)))
        raise ValueError(f"{decoder} changed RGBA at pixel {offset // 4} channel {offset % 4}")


def main(root):
    check(os.environ.get("GITHUB_ACTIONS") == "true"
          and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
          and os.environ.get("RUNNER_OS") == "Linux", "hosted Linux only")
    check(root.parent == Path(os.environ["RUNNER_TEMP"]).resolve()
          and root.name.startswith("md-webp-"), "unexpected fixture directory")
    native = libwebp()
    try:
        from PIL import Image, features
        pillow = features.check("webp")
    except ImportError:
        pillow = False
    check(native or pillow, "no preinstalled WebP decoder")
    cases = json.loads((root / "cases.json").read_text(encoding="utf-8"))
    check(len(cases) == 8, "missing cases")
    for case in cases:
        name = case["name"]
        check(name.isascii() and name.isalpha(), "invalid fixture name")
        size = case["size"]
        src = (root / f"{name}.rgba").read_bytes()
        blob = (root / f"{name}.webp").read_bytes()
        check(len(src) == size[0] * size[1] * 4, "unexpected pixel count")
        icc = (root / "proof.icc").read_bytes() if case["icc"] else b""
        xmp = (root / "proof.xmp").read_bytes() if case["xmp"] else b""
        chunks = read_chunks(blob)
        check(chunks.get(b"ICCP", b"") == icc and chunks.get(b"XMP ", b"") == xmp,
              "ICC/XMP bytes changed")
        check(chunks[b"VP8L"][0] == 47, "expected lossless image")
        decoders = []
        if native:
            verify_pixels(src, native(blob, size), "libwebp")
            decoders.append("libwebp")
        if pillow:
            with Image.open(io.BytesIO(blob)) as im:
                check(list(im.size) == size, "Pillow dimensions")
                check(im.info.get("icc_profile", b"") == icc and im.info.get("xmp", b"") == xmp,
                      "Pillow ICC/XMP bytes changed")
                verify_pixels(src, im.convert("RGBA").tobytes(), "Pillow")
            decoders.append("Pillow")
        print("webp_external", json.dumps({
            "case": name, "size": size, "bytes": len(blob), "rgba": len(src),
            "transparent": src[3::4].count(0), "icc_bytes": len(icc),
            "xmp_bytes": len(xmp), "decoders": decoders,
        }), flush=True)


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
