import sys
from pathlib import Path
from PIL import Image, ImageChops

out = Path(sys.argv[1])
before, after = out / "before", out / "after"
names = sorted({p.name for p in before.glob("*.png")} | {p.name for p in after.glob("*.png")})
same = 0
for name in names:
    if not (before / name).exists() or not (after / name).exists():
        print(f"ONLY ON ONE SIDE {name}")
        continue
    a, b = (Image.open(side / name).convert("RGBA") for side in (before, after))
    if a.size != b.size:
        print(f"OTHER SIZE {name}: {a.size} and {b.size}")
        continue
    if a.tobytes() == b.tobytes():
        same += 1
        continue
    pairs = list(zip(a.getdata(), b.getdata()))
    changed = sum(x != y for x, y in pairs)
    most = max(max(abs(m - n) for m, n in zip(x, y)) for x, y in pairs)
    print(f"DIFFERS {name}: {changed} of {len(pairs)} pixels, largest step {most} of 255")
    zoom = 8 if a.width < 100 else 1
    big = [i.resize((i.width * zoom, i.height * zoom), Image.NEAREST) for i in (a, b, ImageChops.difference(a.convert("RGB"), b.convert("RGB")).convert("RGBA"))]
    sheet = Image.new("RGBA", (sum(i.width for i in big) + 40, big[0].height + 20), (128, 128, 128, 255))
    x = 10
    for i in big:
        sheet.paste(i, (x, 10))
        x += i.width + 10
    (out / "differs").mkdir(exist_ok=True)
    sheet.save(out / "differs" / name)
print(f"SCENES {len(names)} pictures, {same} exactly the same")
