import json, sys
head, body = open(sys.argv[1]).read().split("\n", 1)
report = json.loads(body)
names = [image.get("name", "?") for image in report["usedImages"]]
thread = next(t for t in report["threads"] if t.get("triggered"))
print(report.get("exception"), report.get("termination"))
for frame in thread["frames"][:24]:
    print(" ", names[frame["imageIndex"]], hex(frame["imageOffset"]), frame.get("symbol", ""))
