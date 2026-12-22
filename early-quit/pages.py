import pathlib, re, sys
root, port = pathlib.Path(sys.argv[1]), sys.argv[2]
found = set()
for path in root.iterdir():
    if path.is_file():
        found |= set(re.findall(rb"127\.0\.0\.1:" + port.encode() + rb"/([a-z]+)\.html", path.read_bytes()))
print(",".join(sorted(name.decode() for name in found)) or "none")
