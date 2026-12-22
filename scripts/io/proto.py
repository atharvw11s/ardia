import json, os, random, re, shutil, subprocess, sys, time
from pathlib import Path
import lab, oldwl
OLD = int(os.environ.get("IO_OLD", "0"))
kind, name = sys.argv[1], sys.argv[2]; minutes = float(os.environ.get("IO_MINUTES", "6")); t0 = time.monotonic(); rnd = random.Random(13901)
def say(*a): print("IO", f"{time.monotonic() - t0:6.1f}s", *a, flush=True)
class Labwc(lab.Lab):
    def __init__(self, name):
        super().__init__(name)
        for p in self.procs: p.terminate(); p.wait(5)
        self.rt = Path(f"/tmp/io-{name}-l"); shutil.rmtree(self.rt, ignore_errors=True); self.rt.mkdir(mode=0o700)
        rc = Path("/tmp/labwc"); rc.mkdir(exist_ok=True); (rc / "rc.xml").write_text("<labwc_config></labwc_config>")
        env = {k: v for k, v in self.env.items() if k not in ("WAYLAND_DISPLAY", "SWAYSOCK")}; env.update(XDG_RUNTIME_DIR=str(self.rt), XDG_CURRENT_DESKTOP="labwc:wlroots")
        self.procs = [subprocess.Popen(["labwc", "-d", "-C", str(rc)], env=env, stdout=open(self.out / "labwc.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)]
        self.wait(lambda: any(self.rt.glob("wayland-?")), 15, "labwc"); time.sleep(1)
        self.env = {**env, "WAYLAND_DISPLAY": next(self.rt.glob("wayland-?")).name}
if kind == "mutter":
    from mutter import Mutter
    from gi.repository import GLib
L = {"sway": lab.Lab, "labwc": Labwc}[kind](name) if kind != "mutter" else Mutter(name)
def scale(s):
    if kind == "sway": subprocess.run(["swaymsg", "output", "HEADLESS-1", "scale", str(s)], env=L.env, stdout=subprocess.DEVNULL)
    if kind == "labwc": subprocess.run(["wlr-randr", "--output", "HEADLESS-1", "--scale", str(s)], env=L.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if kind == "mutter":
        D = "org.gnome.Mutter.DisplayConfig"; serial, mons, logical, _ = L.ask(D, "/org/gnome/Mutter/DisplayConfig", D, "GetCurrentState")
        m = mons[0]; cur = next((x for x in m[1] if x[6].get("is-current")), m[1][0]); best = min(cur[5], key=lambda x: abs(x - s))
        L.ask(D, "/org/gnome/Mutter/DisplayConfig", D, "ApplyMonitorsConfig", GLib.Variant("(uua(iiduba(ssa{sv}))a{sv})", (serial, 1, [(0, 0, best, 0, True, [(m[0][0], cur[0], {})])], {})))
def other_output(n):
    if kind == "sway": subprocess.run(["swaymsg", f'[title=".*"] move container to output HEADLESS-{n}'], env=L.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
def mode(w, h):
    if kind == "sway": subprocess.run(["swaymsg", "output", "*", "mode", "--custom", f"{w}x{h}"], env=L.env, stdout=subprocess.DEVNULL)
    if kind == "labwc": subprocess.run(["wlr-randr", "--output", "HEADLESS-1", "--custom-mode", f"{w}x{h}"], env=L.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
s = json.loads((lab.ROOT / "session.json").read_text())
s["profiles"]["work"] = {"id": "work", "name": "Work", "color": "#34C759", "icon": None, "createdAt": 2}; s["profileOrder"].append("work")
s["settings"]["warnBeforeClosingWindow"] = False
L.extra = {"session.json": json.dumps(s), "onboarding.json": '{"version":1,"completedAt":1}'}
steps = []; refused = {}
def do(label, method, **p):
    steps.append((round(time.time(), 3), label))
    r = L.call(method, **p)
    if "error" in r: refused[label] = str(r["error"])[:160]
    return r.get("result") or {}
def alive(): return L.ardia.poll() is None
ERR = re.compile(rb"wl_display[@#]1\.error|Wayland protocol error|WlDisplayCheckForErrors")
def errors(): return [l[:300].decode(errors="replace") for l in (L.out / "ardia.log").read_bytes().splitlines() if ERR.search(l)]
def windows(): return [w["id"] for w in (do("windows", "windows") or []) if w.get("id")]
def tabs(): return [(t.get("id") or t.get("tab"), t.get("window")) for t in (do("list_tabs", "list_tabs") or [])]
verdict = "no crash"
try:
    if kind == "mutter": L.press("shift"); time.sleep(.5)
    extra = {}
    if OLD:
        seen = oldwl.serve(L.rt / L.env["WAYLAND_DISPLAY"], L.rt / "old-wl", OLD, (b"wp_fractional_scale_manager_v1",)); extra["WAYLAND_DISPLAY"] = "old-wl"
    if kind == "sway":
        for c in ("create_output", "output HEADLESS-2 mode --custom 1281x801 position 3000 0 scale 2"): subprocess.run(["swaymsg", *c.split()], env=L.env, stdout=subprocess.DEVNULL)
    L.launch({"ARDIA_BACKGROUND": "0", "ARDIA_TEST_INPUT": "1", "WAYLAND_DEBUG": "client", **extra})
    if OLD: say("proxy", seen)
    say("started", L.call("status").get("result", {}).get("version"))
    log = (L.out / "ardia.log").read_text(errors="replace")
    say("globals", sorted(set(re.findall(r'global\(\d+, "(wl_compositor|wp_fractional_scale_manager_v1|wl_subcompositor|xdg_wm_base|wp_viewporter)", (\d+)\)', log))))
    do("open_window", "open_window", urls=[L.url("two")]); time.sleep(2)
    for i in range(3): do("new_tab", "new_tab", url=L.url(f"t{i}"))
    time.sleep(2); say("windows", windows(), "tab sample", (do("list_tabs", "list_tabs") or [None])[0])
    n = 0; end = time.monotonic() + minutes * 60; counts = {}
    while time.monotonic() < end and alive() and not (n % 25 == 0 and errors()):
        n += 1; W, Ts = windows(), tabs(); act = rnd.choice(["move", "move", "move", "move_shown", "close", "close_shown", "new", "activate", "profile", "settings", "scale", "mode", "window", "sidebar", "output", "output"]); counts[act] = counts.get(act, 0) + 1
        ids = [t for t, _ in Ts if t]
        try:
            if act in ("move", "move_shown") and len(W) > 1 and ids:
                t, w = rnd.choice([x for x in Ts if x[0]]); to = rnd.choice([x for x in W if x != w] or W)
                if act == "move_shown": do("activate", "activate_tab", tab=t)
                do("tab.move", "apply", ops=[{"op": "tab.move", "tabs": [t], "window": to}])
                if rnd.random() < .5: do("activate", "activate_tab", tab=t)
                if rnd.random() < .3: do("tab.move", "apply", ops=[{"op": "tab.move", "tabs": [t], "window": w or to}])
            elif act in ("close", "close_shown") and len(ids) > 3:
                t = rnd.choice(ids)
                if act == "close_shown": do("activate", "activate_tab", tab=t); time.sleep(rnd.choice([0, .02, .1]))
                do("close_tab", "close_tab", tab=t)
            elif act == "new" or len(ids) <= 3: do("new_tab", "new_tab", url=L.url(f"n{n}"), **({"window": rnd.choice(W)} if W else {}))
            elif act == "activate": do("activate", "activate_tab", tab=rnd.choice(ids))
            elif act == "profile": do("nextProfile", "run", command="nextProfile", **({"window": rnd.choice(W)} if W else {}))
            elif act == "settings": do("open settings", "open_url", url="ardia://settings/general"); time.sleep(.6); do("close settings", "input", window="settings", actions=[{"type": "key", "key": "ctrl-w"}])
            elif act == "scale": x = rnd.choice([1, 1.25, 1.5, 2, 3]); steps.append((round(time.time(), 3), f"scale {x}")); scale(x); time.sleep(.2)
            elif act == "mode": w, h = rnd.choice([(1281, 801), (1279, 799), (1280, 800), (1367, 769)]); steps.append((round(time.time(), 3), f"mode {w}x{h}")); mode(w, h)
            elif act == "output": o = rnd.choice([1, 2]); steps.append((round(time.time(), 3), f"to output {o}")); other_output(o)
            elif act == "window" and len(W) < 3: do("open_window", "open_window", urls=[L.url(f"w{n}")])
            elif act == "sidebar": do("toggleSidebar", "run", command="toggleSidebar", **({"window": rnd.choice(W)} if W else {}))
        except (OSError, ValueError) as e: refused[act] = repr(e)[:120]
        time.sleep(rnd.choice([0, .03, .1, .3]))
    say("rounds", n, counts); say("refused by the socket", refused)
except Exception as e: say("PROBLEM", type(e).__name__, e)
finally:
    time.sleep(1); found = errors()
    if not alive(): verdict = f"ARDIA EXITED with {L.ardia.returncode}"
    say("VERDICT", kind, verdict, "| protocol errors", len(found)); [say("ERROR", e) for e in found[:5]]
    if found or not alive():
        lines = (L.out / "ardia.log").read_text(errors="replace").splitlines(); at = next((i for i, l in enumerate(lines) if ERR.search(l.encode())), len(lines))
        for l in [l for l in lines[max(0, at - 400):at + 1] if "->" in l or "error" in l][-45:]: print("IO LAST", l[:210])
        say("last steps", steps[-12:])
    for f in ("sway", "labwc", "mutter"):
        g = L.out / f"{f}.log"
        if g.exists():
            bad = [l[:220] for l in g.read_text(errors="replace").splitlines() if re.search(r"client bug|divisible|multiple of|invalid_size|bad_surface|error in client", l, re.I)]
            say("compositor log", f, len(bad), bad[:6])
    (L.out / "steps.json").write_text(json.dumps(steps)); L.close()
