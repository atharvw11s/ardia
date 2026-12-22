import re, subprocess, sys
from pathlib import Path
from PIL import Image, ImageOps
out = Path(sys.argv[1]); bad = 0
kinds = ["all", "row-asleep-wrong-guess", "tile-asleep-wrong-guess", "tile-back-on-the-sheet", "tile-signed-out"]
expected = {f"{look}-{kind}.png" for look in ("light", "dark") for kind in kinds}
for side in ("before", "after"):
    count = len(list((out / side).glob("*.png")))
    if count != 24:
        print(f"MISSING PICTURES {side}: {count} of 24"); bad = 1
    for look in ("light", "dark"):
        picture = out / side / f"{look}-all.png"
        if not picture.exists():
            continue
        image = Image.open(picture).convert("L")
        image = ImageOps.invert(image) if look == "dark" else image
        image.resize((image.width * 2, image.height * 2)).save("/tmp/words.png")
        read = subprocess.run(["tesseract", "/tmp/words.png", "-", "--psm", "11"], capture_output=True, text=True).stdout
        words = re.findall(r"asleep|awake|guess|address", read.lower())
        print(f"TEXT {side} {look}: {len(words)} known words in {' '.join(read.split())!r}")
        if len(words) < 2:
            print(f"NO TEXT {side} {look}"); bad = 1
names = {p.name for side in ("before", "after") for p in (out / side).glob("*.png")}
def pixels(side, name):
    path = out / side / name
    return Image.open(path).convert("RGBA").tobytes() if path.exists() else None
differs = {n for n in names if pixels("before", n) != pixels("after", n)}
for name in sorted(differs - expected): print("UNEXPECTED DIFFERENCE", name)
for name in sorted(expected - differs): print("EXPECTED A DIFFERENCE", name)
print(f"{len(differs)} differ, {len(names - differs)} are identical")
sys.exit(bad)
