import shutil, json, os, re, subprocess, sys, time
from pathlib import Path
import lab
kind, name = sys.argv[1], sys.argv[2]; t0 = time.monotonic()
def say(*a): print("IO", f"{time.monotonic() - t0:5.1f}s", *a, flush=True)
import hashlib, tarfile, urllib.request
REPRO = r"""
const time = async (fn) => { const a = []; for (let i = 0; i < 6; i++) { const t = Date.now(); await fn(i); a.push(Date.now() - t); } return a.join(' '); };
const raf = p => p.evaluate(() => new Promise(f => requestAnimationFrame(f)));
const move = i => browse('cdp', 'Input.dispatchMouseEvent', JSON.stringify({ type: 'mouseMoved', x: 5 + i, y: 5 }));
const change = (p, i) => p.evaluate(n => { document.body.prepend('change ' + n + ' '); }, i);
const p = await openTab('URL');
const out = { visibility: await p.evaluate(() => document.visibilityState) };
out['1 rAF, untouched page'] = await time(() => raf(p));
out['2 click on blank area'] = await time(() => p.mouse.click(5, 5));
out['3 rAF, one text change before each'] = await time(async i => { await change(p, i); await raf(p); });
out['4 rAF, no further changes'] = await time(() => raf(p));
out['5 bare mouseMoved'] = await time(move);
out['6 click on blank area'] = await time(() => p.mouse.click(5, 5));
return out;
"""
TICK = 'window.n=0;const d=document.createElement("div");d.style.cssText="width:200px;height:200px;background:red";document.body.append(d);(function f(){n++;d.style.transform="translateX("+(n%300)+"px)";requestAnimationFrame(f)})();setInterval(()=>fetch("/log?p=beta&w=f"+n+":"+document.visibilityState),1000);1'
if kind == "x11":
    sys.argv[1:] = ["x11", name]
class X(lab.Lab):
    def __init__(self, name):
        super().__init__(name)
        if kind == "x11":
            q = dict(stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
            self.procs.append(subprocess.Popen(["Xvfb", ":78", "-screen", "0", "1280x900x24"], **q)); time.sleep(1.5)
            self.env = {k: v for k, v in self.env.items() if k != "WAYLAND_DISPLAY"}; self.env.update(DISPLAY=":78", XDG_SESSION_TYPE="x11")
            self.procs.append(subprocess.Popen(["openbox"], env=self.env, **q)); time.sleep(1)
L = X(name)
SHA = "2b1d92816ee2f6fe50765cc98eaa9713c27f70975ca14d627efc3d62905a54bb"; NAME = "ardia-cli-0.11.0-linux-x64.tar.gz"
data = urllib.request.urlopen(f"https://github.com/ardia-browser/plugins/releases/download/cli-v0.11.0/{NAME}", timeout=120).read()
assert hashlib.sha256(data).hexdigest() == SHA; (L.dir / NAME).write_bytes(data)
subprocess.run(["tar", "-xzf", str(L.dir / NAME), "-C", str(L.dir)], check=True); cli = L.dir / "ardia-cli-0.11.0/bin/ardia"
session = json.loads((lab.ROOT / "session.json").read_text()); session.setdefault("settings", {})["cliControl"] = True
L.extra = {"session.json": json.dumps(session), "onboarding.json": '{"version":1,"completedAt":1}'}
L.launch({"ARDIA_BACKGROUND": "0"}, (("--ozone-platform=x11",) if kind == "x11" else ()) + (("--enable-features=" + os.environ["IO_FEATURES"],) if os.environ.get("IO_FEATURES") else ()))
env = {**L.env, "ARDIA_DATA_DIR": str(L.dir / "p"), "ARDIA_CONTROL_SOCKET": str(L.sock), "ARDIA_SOCKET": str(L.sock)}
env.pop("ARDIA_INSTANCE", None)
def run(*a, wait=70, text=None):
    b = time.monotonic()
    try: r = subprocess.run([str(cli), *a], env=env, capture_output=True, text=True, timeout=wait, input=text); out = (r.stdout + r.stderr).strip(); code = r.returncode
    except subprocess.TimeoutExpired: out, code = "", "timeout"
    say(f"$ ardia {' '.join(a)[:70]} -> {code} in {time.monotonic() - b:.1f}s |", out[:1500].replace("\n", " / ")); return out
HZ = os.sysconf("SC_CLK_TCK")
def cpu():
    total = {}; up = {}
    for p in os.listdir("/proc"):
        try: up[p] = Path(f"/proc/{p}/stat").read_text().rsplit(")", 1)[1].split()[1] if p.isdigit() else "0"
        except OSError: pass
    def ours(p):
        while p in up and p != "0":
            if p == str(L.ardia.pid): return True
            p = up[p]
        return False
    for p in up:
        if not ours(p): continue
        try:
            line = Path(f"/proc/{p}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace")
            if "crashpad" in line.split(" ")[0]: continue
            f = Path(f"/proc/{p}/stat").read_text().rsplit(")", 1)[1].split(); m = re.search(r"--type=(\S+)", line)
            k = m.group(1) if m else "browser"; total[k] = total.get(k, 0) + int(f[11]) + int(f[12])
        except OSError: pass
    return total
def measure(label, seconds=10):
    a = cpu(); b = time.monotonic(); time.sleep(seconds); c = cpu(); s = time.monotonic() - b
    say("CPU", label, {k: f"{100 * (c.get(k, 0) - a.get(k, 0)) / HZ / s:.1f}%" for k in sorted(c)}, f"total {100 * (sum(c.values()) - sum(a.values())) / HZ / s:.1f}% of one core")
def rate(label, seconds=10):
    a = cpu(); b = time.monotonic(); time.sleep(seconds); c = cpu(); d = time.monotonic() - b
    got = [(int(w[1:].split(":")[0]), t, w.split(":")[1]) for p, w, t in list(L.logs) if p == "beta" and w.startswith("f") and t > b]
    frames = f"{(got[-1][0] - got[0][0]) / (got[-1][1] - got[0][1]):.1f} frames/s, {got[-1][2]}" if len(got) > 1 else f"{len(got)} page reports"
    say("RESULT", label, "|", frames, "| CPU", {k: f"{100 * (c[k] - a.get(k, 0)) / HZ / d:.1f}%" for k in sorted(c)}, f"total {100 * (sum(c.values()) - sum(a.values())) / HZ / d:.1f}% of one core")
def daemons():
    out = []
    for p in os.listdir("/proc"):
        try:
            if p.isdigit() and re.search(r"ardia\S*\x00daemon", Path(f"/proc/{p}/cmdline").read_text(errors="replace")): out.append(int(p))
        except OSError: pass
    return out
for _ in range(20):
    if "unreachable" not in run("browse", "tab", "list"): break
    time.sleep(1)
try:
    say("front page", str(L.call("new_tab", url=L.url("gamma")))[:100]); time.sleep(4); rate("nothing held")
    def colours():
        r = subprocess.run(["identify", "-format", "%wx%h:%k", str(L.out / "x.png")], capture_output=True, text=True).stdout
        return r or "none"
    for place in ("background", "shown"):
        for moving in (False, True):
            for how in (["screenshot", "--full"], ["screenshot"], ["set-viewport", "--full"]):
                took = []; saw = set()
                for n in range(6):
                    run("browse", "close"); run("browse", "open", L.url("beta"), *(["--show"] if place == "shown" else []))
                    if how[0] == "set-viewport":
                        if place == "shown": continue
                        run("browse", "set", "viewport", "390", "844", "3")
                    if moving: run("browse", "eval", TICK); time.sleep(1)
                    b = time.monotonic(); run("browse", "screenshot", *how[1:], str(L.out / "x.png"), wait=12); s = time.monotonic() - b
                    ok = (L.out / "x.png").exists(); took.append(f"{s:.1f}" + ("" if ok else "!"))
                    if ok: saw.add(colours()); shutil.copy(L.out / "x.png", L.out / f"{place}-{int(moving)}-{how[0]}{len(how)}.png"); (L.out / "x.png").unlink()
                if took: say("FULL", place, "animated" if moving else "idle", " ".join(how), "| seconds, ! means no picture |", " ".join(took), "| size:colours", sorted(saw)[:4])
except Exception as e: say("PROBLEM", type(e).__name__, e)
finally: L.close()
