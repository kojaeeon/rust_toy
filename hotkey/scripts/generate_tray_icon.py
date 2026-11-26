"""SVG에서 Windows ICO를 재생성한다. 개발 시에만 Pillow, CairoSVG가 필요하다."""
from io import BytesIO
from pathlib import Path

import cairosvg
from PIL import Image

assets = Path(__file__).resolve().parents[1] / "assets"
png = cairosvg.svg2png(url=str(assets / "hotkeys.svg"), output_width=256, output_height=256)
image = Image.open(BytesIO(png)).convert("RGBA")
image.save(assets / "hotkeys.ico", sizes=[(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 256)])
