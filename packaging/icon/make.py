"""The packages' icon (docs/RUST.md stage 15b-3): the puppi3 puppy with an equalizer badge in Traktor's colour scale.

Run by hand when the icon changes; the files it writes are checked in, so CI needs no image tools:
    python3 packaging/icon/make.py <puppi3-icon-1024.png>
Needs rsvg-convert (Homebrew's librsvg) and, for the .icns, macOS' iconutil. Writes beside this file: icon-1024.png
(the master), icon-256.png (Linux' app menu), icon.ico (Windows: PNG entries 16 to 256 px) and icon.icns (macOS).
"""
import base64
import pathlib
import struct
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
# the colour scale, hard (red) to open (magenta): red, orange, yellow, cyan, magenta
BARS = [(150, "#e8383d"), (215, "#f5862a"), (120, "#f6cf2a"), (185, "#33c3d6"), (95, "#e040b5")]


def svg(base: pathlib.Path) -> str:
    b64 = base64.b64encode(base.read_bytes()).decode()
    bars = "".join(f'<rect x="{800 - 104 + i * 52 - 19}" y="{915 - h}" width="38" height="{h}" rx="12" fill="{c}"/>'
                   for i, (h, c) in enumerate(BARS))
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
            f'<image href="data:image/png;base64,{b64}" x="0" y="0" width="1024" height="1024"/>'
            '<circle cx="800" cy="815" r="178" fill="#241530" stroke="#ffffff" stroke-width="26"/>'
            f'{bars}</svg>')


def png(src: pathlib.Path, size: int, out: pathlib.Path) -> None:
    subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), str(src), "-o", str(out)], check=True)


def ico(pngs: list[tuple[int, bytes]]) -> bytes:
    """An .ico of PNG entries (Windows Vista on)."""
    head = struct.pack("<HHH", 0, 1, len(pngs))
    offset = 6 + 16 * len(pngs)
    entries, body = b"", b""
    for size, data in pngs:
        s = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", s, s, 0, 0, 1, 32, len(data), offset + len(body))
        body += data
    return head + entries + body


def main() -> None:
    base = pathlib.Path(sys.argv[1])
    with tempfile.TemporaryDirectory() as t:
        t = pathlib.Path(t)
        src = t / "icon.svg"
        src.write_text(svg(base))
        png(src, 1024, HERE / "icon-1024.png")
        png(src, 256, HERE / "icon-256.png")
        sizes = [16, 24, 32, 48, 64, 128, 256]
        for s in sizes:
            png(src, s, t / f"{s}.png")
        (HERE / "icon.ico").write_bytes(ico([(s, (t / f"{s}.png").read_bytes()) for s in sizes]))
        iconset = t / "icon.iconset"
        iconset.mkdir()
        for s in [16, 32, 128, 256, 512]:
            png(src, s, iconset / f"icon_{s}x{s}.png")
            png(src, 2 * s, iconset / f"icon_{s}x{s}@2x.png")
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(HERE / "icon.icns")], check=True)
    print("icon-1024.png, icon-256.png, icon.ico and icon.icns written in", HERE)


if __name__ == "__main__":
    main()
