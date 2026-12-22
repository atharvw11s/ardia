import os, shutil, subprocess, time
from pathlib import Path
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib
import lab
RD, SC = "org.gnome.Mutter.RemoteDesktop", "org.gnome.Mutter.ScreenCast"
KEYS = {"alt": 56, "f4": 62, "shift": 42}
class Mutter(lab.Lab):
    def __init__(self, name):
        self.name, self.logs = name, []
        self.dir, self.out, self.rt = lab.ROOT / "data" / name, lab.ROOT / "out" / name, Path(f"/tmp/io-{name}")
        for d in (self.dir, self.out, self.rt): shutil.rmtree(d, ignore_errors=True); d.mkdir(mode=0o700, parents=True)
        env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
        env.update(XDG_RUNTIME_DIR=str(self.rt), LIBGL_ALWAYS_SOFTWARE="1", XDG_CURRENT_DESKTOP="GNOME", GSETTINGS_BACKEND="memory")
        o = lambda n: dict(env=env, stdout=open(self.out / f"{n}.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)
        self.procs = [subprocess.Popen(["pipewire"], **o("pipewire"))]; time.sleep(1)
        self.procs.append(subprocess.Popen(["wireplumber"], **o("wireplumber"))); time.sleep(1)
        self.procs.append(subprocess.Popen(["mutter", "--headless", "--wayland", "--no-x11", "--virtual-monitor", os.environ.get("IO_MON", "1280x900")], **o("mutter")))
        self.wait(lambda: any(self.rt.glob("wayland-?")), 30, "mutter"); time.sleep(2)
        self.disp = str(next(self.rt.glob("wayland-?")))
        self.env = {**env, "WAYLAND_DISPLAY": os.path.basename(self.disp), "XDG_SESSION_TYPE": "wayland", "HOME": str(self.dir)}
        self.app, self.film, self.http = "base", False, type("H", (), {"shutdown": lambda s: None})()
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        self.remote = self.ask(RD, "/org/gnome/Mutter/RemoteDesktop", RD, "CreateSession")[0]
        sid = self.ask(RD, self.remote, "org.freedesktop.DBus.Properties", "Get", GLib.Variant("(ss)", (RD + ".Session", "SessionId")))[0]
        cast = self.ask(SC, "/org/gnome/Mutter/ScreenCast", SC, "CreateSession", GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", sid)},)))[0]
        self.stream = self.ask(SC, cast, SC + ".Session", "RecordMonitor", GLib.Variant("(sa{sv})", ("", {"cursor-mode": GLib.Variant("u", 1)})))[0]
        node = []
        self.bus.signal_subscribe(SC, SC + ".Stream", "PipeWireStreamAdded", self.stream, None, 0, lambda *a: node.append(a[5].unpack()[0]))
        self.ask(RD, self.remote, RD + ".Session", "Start")
        ctx = GLib.MainContext.default(); end = time.monotonic() + 15
        while not node and time.monotonic() < end: ctx.iteration(False); time.sleep(.02)
        self.rec = subprocess.Popen(["gst-launch-1.0", "-e", "pipewiresrc", f"path={node[0]}", "do-timestamp=true", "keepalive-time=100", "!", "videoconvert", "!", "videorate", "!", "video/x-raw,framerate=30/1", "!", "x264enc", "tune=zerolatency", "speed-preset=ultrafast", "bitrate=6000", "!", "h264parse", "!", "mp4mux", "!", "filesink", f"location={self.out}/film.mp4"], **o("gst")); self.began = time.monotonic()
        self.procs.append(self.rec); self.marks = []
    def ask(self, name, path, iface, method, args=None):
        return self.bus.call_sync(name, path, iface, method, args, None, 0, 15000, None).unpack()
    def tell(self, method, args): self.ask(RD, self.remote, RD + ".Session", method, args)
    def start(self, env): self.press("shift"); time.sleep(.5); self.launch(env); time.sleep(1)
    def seat(self, i): return None
    def click_at(self, x, y):
        for px, py in ((x - 6, y - 6), (x, y)): self.tell("NotifyPointerMotionAbsolute", GLib.Variant("(sdd)", (self.stream, float(px), float(py)))); time.sleep(.2)
        for down in (True, False): self.tell("NotifyPointerButton", GLib.Variant("(ib)", (0x110, down))); time.sleep(.08)
    def press(self, *k):
        for down, keys in ((True, k), (False, tuple(reversed(k)))):
            for i in keys: self.tell("NotifyKeyboardKeycode", GLib.Variant("(ub)", (KEYS[i], down))); time.sleep(.04)
    def shot(self, n): self.marks.append((n, time.monotonic() - self.began))
    def close(self):
        import signal
        self.rec.send_signal(signal.SIGINT)
        try: self.rec.wait(15)
        except Exception: pass
        for n, at in self.marks: subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-ss", f"{max(0, at - .3):.2f}", "-i", str(self.out / "film.mp4"), "-frames:v", "1", str(self.out / f"{n}.png")])
        super().close()
