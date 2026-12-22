import json, os, re, subprocess, threading, time
from pathlib import Path
import lab
L = lab.Lab("viewport"); t0 = time.monotonic()
def say(*a): print("IO", f"{time.monotonic() - t0:5.1f}s", *a, flush=True)
import hashlib, tarfile, urllib.request
SHA = "2b1d92816ee2f6fe50765cc98eaa9713c27f70975ca14d627efc3d62905a54bb"; NAME = "ardia-cli-0.11.0-linux-x64.tar.gz"
data = urllib.request.urlopen(f"https://github.com/ardia-browser/plugins/releases/download/cli-v0.11.0/{NAME}", timeout=120).read()
assert hashlib.sha256(data).hexdigest() == SHA; (L.dir / NAME).write_bytes(data)
subprocess.run(["tar", "-xzf", str(L.dir / NAME), "-C", str(L.dir)], check=True); cli = L.dir / "ardia-cli-0.11.0/bin/ardia"
cli = Path(os.environ["IO_CLI"]) if os.environ.get("IO_CLI") else cli
session = json.loads((lab.ROOT / "session.json").read_text()); session.setdefault("settings", {})["cliControl"] = True
L.extra = {"session.json": json.dumps(session), "onboarding.json": '{"version":1,"completedAt":1}'}
L.launch({"ARDIA_BACKGROUND": "0"})
def cmd(p):
    try: return Path(f"/proc/{p}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace")
    except OSError: return ""
main = next(int(p) for p in os.listdir("/proc") if p.isdigit() and "lib/ardia/ardia" in cmd(p) and "--type=" not in cmd(p) and "crashpad" not in cmd(p))
say("app pid", main, "cli", cli)
def clients():
    out = subprocess.run(["ss", "-xpH"], capture_output=True, text=True).stdout
    return sum(1 for l in out.splitlines() if "ArdiaControl.sock" in l and "ESTAB" in l)
peak = [0]; stop = []
def watch():
    while not stop: peak[0] = max(peak[0], clients()); time.sleep(.02)
threading.Thread(target=watch, daemon=True).start()
env = {**L.env, "ARDIA_DATA_DIR": str(L.dir / "p"), "ARDIA_CONTROL_SOCKET": str(L.sock), "ARDIA_SOCKET": str(L.sock)}
def run(*a, wait=70):
    b = time.monotonic(); peak[0] = clients()
    try: r = subprocess.run([str(cli), *a], env=env, capture_output=True, text=True, timeout=wait); out = (r.stdout + r.stderr).strip(); code = r.returncode
    except subprocess.TimeoutExpired as e: out, code = f"TIMEOUT {(e.stdout or b'')[-200:]}", "timeout"
    say(f"$ ardia {' '.join(a)[:110]} -> {code} in {time.monotonic() - b:.1f}s, app alive={Path(f'/proc/{main}').exists()}, socket clients {clients()} peak {peak[0]} |", out[:700].replace("\n", " / "))
    return out
try:
    run("--version"); run("browse", "--help", wait=20) if False else None
    for _ in range(20):
        if "unreachable" not in run("browse", "tab", "list"): break
        time.sleep(1)
    run("browse", "open", L.url("alpha")); say("tabs", [t.get("url") for t in L.tabs()])
    for _ in range(3): run("browse", "set", "viewport", "390", "844", "3")
    say("status", str(L.call("status"))[:300])
    run("browse", "eval", "JSON.stringify([innerWidth, innerHeight, devicePixelRatio, document.visibilityState])")
    import socket
    run("browse", "open", L.url("beta"))
    for want in (5, 6, 7, 9):
        run("browse", "close"); run("browse", "open", L.url("beta")); crowd = []
        for _ in range(want): c = socket.socket(socket.AF_UNIX); c.connect(str(L.sock)); crowd.append(c); time.sleep(.05)
        time.sleep(.5); say(f"CROWD {want}"); run("browse", "set", "viewport", "400", "915", "2")
        for c in crowd: c.close()
        time.sleep(1.5)
    run("browse", "close"); run("browse", "open", L.url("beta")); crowd = []
    for _ in range(7): c = socket.socket(socket.AF_UNIX); c.connect(str(L.sock)); crowd.append(c); time.sleep(.05)
    threading.Timer(.8, lambda: [c.close() for c in crowd]).start(); say("CROWD 7 that leaves after 0.8 s"); run("browse", "set", "viewport", "400", "915", "2")
    run("browse", "set", "viewport", "412", "915", "2")
    run("browse", "close"); time.sleep(2)
    say("daemons left", [cmd(p)[:120] for p in os.listdir("/proc") if p.isdigit() and "daemon" in cmd(p) and "ardia" in cmd(p) and "dbus" not in cmd(p)])
finally:
    stop.append(1); L.close(); log = (L.out / "ardia.log").read_text(errors="replace")
    for l in log.splitlines():
        if re.search(r"panick|fatal|SIG|crash|control|offscreen|off-screen|cli|refus", l, re.I) and "crashpad" not in l: print("LOG", l[:260])
    for f in sorted((L.dir / "p").rglob("*.log"))[:6]: print("FILE", f.name, f.read_text(errors="replace")[-900:].replace("\n", " / "))
