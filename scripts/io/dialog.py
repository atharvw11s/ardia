import json, os, re, shutil, signal, subprocess, sys, threading, time
from pathlib import Path
import lab
kind, name = sys.argv[1], sys.argv[2]
SPOTS = dict(search=(100, 25), firstResult=(100, 75), turnOn=(829, 586), kitClose=(573, 446), connect=(673, 586), showCode=(334, 352))
if kind != "x11": SPOTS.update(search=(100, 65), firstResult=(100, 115))
lab.KEYS["f4"] = 62
t0 = time.monotonic()
def say(*a): print("IO", f"{time.monotonic() - t0:5.1f}s", *a, flush=True)
class Wayland(lab.Lab):
    def __init__(self, name):
        self.name, self.logs = name, []
        self.dir, self.out, self.rt = lab.ROOT / "data" / name, lab.ROOT / "out" / name, Path(f"/tmp/io-{name}")
        for d in (self.dir, self.out, self.rt): shutil.rmtree(d, ignore_errors=True); d.mkdir(mode=0o700, parents=True)
        rc = Path("/tmp/labwc"); rc.mkdir(exist_ok=True)
        (rc / "rc.xml").write_text('<labwc_config><placement><policy>center</policy></placement><keyboard><keybind key="A-F4"><action name="Close"/></keybind></keyboard><mouse><default/></mouse></labwc_config>')
        env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
        env.update(XDG_RUNTIME_DIR=str(self.rt), WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", WLR_RENDERER="pixman", XDG_CURRENT_DESKTOP="labwc:wlroots")
        self.procs = [subprocess.Popen(["labwc", "-d", "-C", str(rc)], env=env, stdout=open(self.out / "labwc.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)]
        self.wait(lambda: any(self.rt.glob("wayland-?")), 15, "labwc"); time.sleep(1)
        self.disp = str(next(self.rt.glob("wayland-?")))
        self.env = {**env, "WAYLAND_DISPLAY": os.path.basename(self.disp), "XDG_SESSION_TYPE": "wayland", "HOME": str(self.dir)}
        self.app, self.film = "base", True
        self.http = type("H", (), {"shutdown": lambda s: None})()
    def start(self, env):
        say("outputs", subprocess.run(["wlr-randr", "--output", "HEADLESS-1", "--custom-mode", "1280x900"], env=self.env, capture_output=True, text=True).stderr.strip()[:200])
        self.w, self.h = 1280, 900
        self.launch(env); self.s = self.seat(0)
    def click_at(self, x, y):
        self.s.move(x - 4, y - 4, self.w, self.h); time.sleep(.2); self.s.move(x, y, self.w, self.h); time.sleep(.2)
        import struct
        for st in (1, 0):
            self.s.send(self.s.pt, 2, struct.pack("<III", self.s.t(), 0x110, st)); self.s.send(self.s.pt, 4); self.s.sync(); time.sleep(.08)
    def press(self, *k): self.s.key(*k)
class X11:
    def __init__(self, name):
        self.name, self.dir, self.out = name, lab.ROOT / "data" / name, lab.ROOT / "out" / name
        for d in (self.dir, self.out): shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True, mode=0o700)
        rt = Path(f"/tmp/io-{name}"); shutil.rmtree(rt, ignore_errors=True); rt.mkdir(mode=0o700)
        env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY",)}
        self.env = {**env, "DISPLAY": ":77", "XDG_RUNTIME_DIR": str(rt), "XDG_SESSION_TYPE": "x11", "HOME": str(self.dir)}
        q = dict(stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        self.procs = [subprocess.Popen(["Xvfb", ":77", "-screen", "0", "1280x900x24"], **q)]; time.sleep(1.5)
        self.procs.append(subprocess.Popen(["openbox"], env=self.env, **q)); time.sleep(1)
    wait = lab.Lab.wait
    call = lab.Lab.call
    def start(self, env):
        self.procs.append(subprocess.Popen(["ffmpeg", "-y", "-loglevel", "error", "-f", "x11grab", "-framerate", "30", "-video_size", "1280x900", "-i", ":77", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", str(self.out / "film.mp4")], env=self.env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)); self.rec = self.procs[-1]
        d = self.dir / "p"; d.mkdir(mode=0o700); shutil.copy(lab.ROOT / "session.json", d / "session.json")
        self.ardia = subprocess.Popen([str(lab.ROOT / "app/base/bin/ardia"), "--no-sandbox", "--ozone-platform=x11"], env={**self.env, "ARDIA_DATA_DIR": str(d), "RUST_LOG": "info", **env}, stdout=open(self.out / "ardia.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)
        self.procs.append(self.ardia); self.sock = d / "ArdiaControl.sock"
        self.wait(self.sock.exists, 60, "control socket"); self.wait(lambda: self.call("status").get("result", {}).get("started"), 30, "start")
    def x(self, *a): return subprocess.run(a, env=self.env, capture_output=True, text=True).stdout
    def click_at(self, x, y): self.x("xdotool", "mousemove", str(x), str(y)); time.sleep(.2); self.x("xdotool", "click", "1")
    def press(self, *k): self.x("xdotool", "key", "+".join({"alt": "alt", "f4": "F4"}.get(i, i) for i in k))
    def shot(self, n): self.x("import", "-window", "root", str(self.out / f"{n}.png"))
    def close(self):
        self.rec.send_signal(signal.SIGINT); self.rec.wait(10)
        for p in reversed(self.procs):
            try: os.killpg(p.pid, signal.SIGTERM); p.wait(5)
            except Exception: pass
if kind == "mutter": from mutter import Mutter
L = Mutter(name) if kind == "mutter" else (Wayland if kind == "wayland" else X11)(name)
log = lambda: (L.out / "ardia.log").read_text(errors="replace") if (L.out / "ardia.log").exists() else ""
checks = lambda: re.findall(r"\[sync\] device owner check[^\n]*", log())
def windows():
    if kind != "x11": return []
    order = L.x("xprop", "-root", "_NET_CLIENT_LIST_STACKING").split("#")[-1].replace(" ", "").strip().split(",")
    return [(w, L.x("xdotool", "getwindowname", w).strip(), L.x("xprop", "-id", w, "WM_TRANSIENT_FOR").strip()) for w in order if w.startswith("0x")]
try:
    env = {"ARDIA_TEST_INPUT": "1", "DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/tmp/none", "ARDIA_BACKGROUND": "0"}
    if kind != "x11": env["WAYLAND_DEBUG"] = "client"
    L.start(env); say("started"); time.sleep(3)
    click = lambda s: L.call("input", window="settings", actions=[{"type": "click", "x": SPOTS[s][0], "y": SPOTS[s][1]}])
    L.call("open_url", url="ardia://settings/general"); time.sleep(3); L.shot("0-settings")
    click("search"); L.call("input", window="settings", actions=[{"type": "text", "text": "sync"}]); time.sleep(.7); click("firstResult"); time.sleep(1.3)
    click("turnOn"); L.wait(lambda: L.call("sync.status").get("result", {}).get("enabled") is True, 30, "sync on"); time.sleep(1)
    click("kitClose"); time.sleep(1); click("connect"); time.sleep(1.3); L.shot("1-connect"); say("ready", windows())
    say("Show Code:", json.dumps(click("showCode"))[:120]); time.sleep(3); L.shot("2-asked"); say("asked; log", checks()[-1:], "windows", windows())
    cx, cy = [int(v) for v in (sys.argv[3] if len(sys.argv) > 3 else "300,160").split(",")]
    L.click_at(cx, cy); time.sleep(2.5); L.shot("3-settings-clicked"); say("clicked Settings at", cx, cy, "; windows", windows(), "; answers", checks()[-1:])
    if "keep" not in sys.argv:
        L.press("alt", "f4"); say("pressed Alt+F4"); time.sleep(3); L.shot("4-settings-closed"); say("answers", checks(), "windows", windows())
    if kind != "x11":
        lines = [l for l in log().splitlines() if "set_parent" in l or "set_title(\"Confirm" in l]; say("wayland", lines[-6:])
except Exception as e: say("PROBLEM", type(e).__name__, e, checks()[-2:])
finally:
    L.shot("9-end"); L.close()
    full = log(); (L.out / "ardia.log").write_text("\n".join(l for l in full.splitlines() if not re.match(r"^\[ *\d+\.\d+\]", l) or "set_parent" in l or "set_title" in l)[-60000:])
