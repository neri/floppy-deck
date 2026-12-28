"""Run python3 tools/render_ui.py Inter-4.1.zip icons-3.34.1.tgz with Pillow and GdkPixbuf.

https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
https://registry.npmjs.org/@tabler/icons/-/icons-3.34.1.tgz
"""
from io import BytesIO
from pathlib import Path
from sys import argv
from tarfile import open as open_tar
from zipfile import ZipFile

import gi
from PIL import Image, ImageDraw, ImageFont

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

output = Path(__file__).resolve().parents[1] / "src/ui/assets"
output.mkdir(exist_ok=True)


def pack(mask):
    pixels = mask.tobytes()
    return bytes((a & 0xf0) | (b >> 4) for a, b in zip(pixels[::2], pixels[1::2]))


with ZipFile(argv[1]) as archive:
    (output / "Inter-LICENSE.txt").write_bytes(archive.read("LICENSE.txt"))
    for size, side, baseline in [(14, 20, 15), (16, 20, 16), (19, 24, 19)]:
        ttf = archive.read("extras/ttf/Inter-SemiBold.ttf")
        font = ImageFont.truetype(BytesIO(ttf), size)
        masks = bytearray()
        for char in map(chr, range(32, 127)):
            glyph = Image.new("L", (side, side))
            ImageDraw.Draw(glyph).text((side // 2, baseline), char, 255, font, anchor="ms")
            masks.append(round(font.getlength(char)))
            masks.extend(pack(glyph))
        (output / f"inter{size}.bin").write_bytes(masks)


icons = """folder player-eject lock lock-open menu-2 chevron-left chevron-right
x plus info-circle check arrow-back-up alert-triangle device-floppy device-sd-card
sun moon usb gauge volume volume-off download""".split()
with open_tar(argv[2]) as archive:
    (output / "Tabler-LICENSE.txt").write_bytes(archive.extractfile("package/LICENSE").read())
    for name in icons + ["download-large"]:
        side = 56 if name == "download-large" else 24
        svg = archive.extractfile(f"package/icons/outline/{name.removesuffix('-large')}.svg")
        loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
        loader.set_size(side * 4, side * 4)
        loader.write(svg.read())
        loader.close()
        buf = loader.get_pixbuf()
        image = Image.frombytes("RGBA", (side * 4, side * 4), buf.get_pixels())
        mask = image.getchannel("A").resize((side, side), Image.Resampling.LANCZOS)
        assert mask.getextrema()[0] == 0 and mask.getextrema()[1] >= 220, name
        (output / f"{name}.bin").write_bytes(pack(mask))
