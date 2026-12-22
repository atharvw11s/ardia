import ctypes, http.server, json, os, shutil, signal, socket, struct, subprocess, sys, threading, time, urllib.parse
from pathlib import Path

ROOT = Path.home() / "inputowner"

def pad(b): return b + b"\0" * (-len(b) % 4)
def wstr(s):
    b = s.encode() + b"\0"
    return struct.pack("<I", len(b)) + pad(b)

def keymap_text():
    x = ctypes.CDLL("libxkbcommon.so.0")
    x.xkb_context_new.restype = ctypes.c_void_p
    x.xkb_keymap_new_from_names.restype = ctypes.c_void_p
    x.xkb_keymap_new_from_names.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_int]
    x.xkb_keymap_get_as_string.restype = ctypes.c_char_p
    x.xkb_keymap_get_as_string.argtypes = [ctypes.c_void_p, ctypes.c_int]
    class Names(ctypes.Structure):
        _fields_ = [(n, ctypes.c_char_p) for n in ("rules", "model", "layout", "variant", "options")]
    n = Names(b"evdev", b"pc105", b"us", b"", b"")
    return x.xkb_keymap_get_as_string(x.xkb_keymap_new_from_names(x.xkb_context_new(0), ctypes.byref(n), 0), 1)

KEYS = {c: k for row, base in (("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44), ("1234567890", 2)) for k, c in enumerate(row, base)}
KEYS.update({"ret": 28, "esc": 1, "tab": 15, ".": 52, "/": 53, "-": 12, "ctrl": 29, "shift": 42, "alt": 56, " ": 57})
MODS = {"shift": 1, "ctrl": 4, "alt": 8}

class Seat:
    def __init__(self, display, index):
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(display)
        self.next = 2; self.buf = b""; self.globals = []; self.display_error = None
        self.reg = self.id(); self.send(1, 1, struct.pack("<I", self.reg)); self.sync()
        seats = [g for g in self.globals if g[1] == "wl_seat"]
        self.seat = self.bind(seats[index], 7)
        km = self.bind(next(g for g in self.globals if g[1] == "zwp_virtual_keyboard_manager_v1"), 1)
        pm = self.bind(next(g for g in self.globals if g[1] == "zwlr_virtual_pointer_manager_v1"), 1)
        self.kb, self.pt = self.id(), self.id()
        self.send(km, 0, struct.pack("<II", self.seat, self.kb))
        self.send(pm, 0, struct.pack("<II", self.seat, self.pt))
        text = keymap_text() + b"\0"
        fd = os.memfd_create("keymap"); os.write(fd, text)
        self.send(self.kb, 0, struct.pack("<II", 1, len(text)), fd)
        self.send(self.kb, 2, struct.pack("<IIII", 0, 0, 0, 0)); self.sync()
    def id(self): self.next += 1; return self.next - 1
    def send(self, obj, op, body=b"", fd=None):
        m = struct.pack("<II", obj, (8 + len(body)) << 16 | op) + body
        socket.send_fds(self.s, [m], [fd]) if fd is not None else self.s.sendall(m)
    def bind(self, g, v):
        i = self.id(); self.send(self.reg, 0, struct.pack("<I", g[0]) + wstr(g[1]) + struct.pack("<II", min(v, g[2]), i)); return i
    def sync(self):
        cb = self.id(); self.send(1, 0, struct.pack("<I", cb)); done = False
        while not done:
            self.buf += self.s.recv(65536)
            while len(self.buf) >= 8:
                o, h = struct.unpack("<II", self.buf[:8]); n = h >> 16
                if len(self.buf) < n: break
                b, self.buf = self.buf[8:n], self.buf[n:]
                if o == self.reg and h & 0xffff == 0:
                    name, l = struct.unpack("<II", b[:8]); t = b[8:8 + l - 1].decode()
                    self.globals.append((name, t, struct.unpack("<I", b[8 + (l + 3 & ~3):][:4])[0]))
                elif o == 1 and h & 0xffff == 0: raise RuntimeError(f"wayland error {b!r}")
                elif o == cb: done = True
    def t(self): return int(time.monotonic() * 1000) & 0xffffffff
    def key(self, *chord):
        mods = 0
        for k in chord:
            self.send(self.kb, 1, struct.pack("<III", self.t(), KEYS[k], 1))
            if k in MODS: mods |= MODS[k]; self.send(self.kb, 2, struct.pack("<IIII", mods, 0, 0, 0))
            time.sleep(.012)
        for k in reversed(chord):
            self.send(self.kb, 1, struct.pack("<III", self.t(), KEYS[k], 0))
            if k in MODS: mods &= ~MODS[k]; self.send(self.kb, 2, struct.pack("<IIII", mods, 0, 0, 0))
            time.sleep(.012)
        self.sync()
    def type(self, text):
        for c in text: self.key("shift", ";") if c == ":" else self.key(c)
    def move(self, x, y, w=1280, h=800):
        self.send(self.pt, 1, struct.pack("<IIIII", self.t(), x, y, w, h)); self.send(self.pt, 4); self.sync()
    def click(self, x, y, button=0x110):
        self.move(x - 3, y - 3); time.sleep(.05); self.move(x, y); time.sleep(.08)
        for state in (1, 0):
            self.send(self.pt, 2, struct.pack("<III", self.t(), button, state)); self.send(self.pt, 4); self.sync(); time.sleep(.04)
    def wheel(self, steps):
        for _ in range(steps):
            self.send(self.pt, 5, struct.pack("<I", 0)); self.send(self.pt, 3, struct.pack("<IIi", self.t(), 0, 15 * 256)); self.send(self.pt, 4); self.sync(); time.sleep(.03)
KEYS[";"] = 39

PAGE = """<!doctype html><title>%s</title><style>body{margin:0;background:%s;font:28px sans-serif;height:4000px}
input{font:28px sans-serif;margin:40px;width:420px;padding:16px}#n{position:fixed;top:140px;left:40px}</style>
<input id=f autocomplete=off><div id=n>clicks 0, keys 0, scroll 0</div><script>
let c=0,k=0;const me=%s;const say=(w)=>{n.textContent=`clicks ${c}, keys ${k}, scroll ${scrollY|0}`;fetch('/log?p='+me+'&w='+w,{keepalive:true})};
addEventListener('mousedown',()=>{c++;say('click')},true);addEventListener('keydown',()=>{k++;say('key')},true);
addEventListener('scroll',()=>say('scroll'));
f.oninput=()=>{say('input');if(me.startsWith('guard')){onbeforeunload=e=>{e.preventDefault();e.returnValue=true};say('armed')}};</script>"""

class Lab:
    def __init__(self, name, app="base", seats=1, film=False):
        self.name, self.logs = name, []
        self.dir = ROOT / "data" / name; shutil.rmtree(self.dir, ignore_errors=True)
        self.rt = Path(f"/tmp/io-{name}"); shutil.rmtree(self.rt, ignore_errors=True)
        for d in (self.dir, self.rt): d.mkdir(mode=0o700, parents=True)
        self.out = ROOT / "out" / name; shutil.rmtree(self.out, ignore_errors=True); self.out.mkdir(parents=True)
        lab = self
        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a): pass
            def do_GET(self):
                u = urllib.parse.urlparse(self.path); q = urllib.parse.parse_qs(u.query); body = b""
                p = u.path.strip("/")
                if p == "log": lab.logs.append((q["p"][0], q["w"][0], time.monotonic()))
                elif "." not in p:
                    lab.logs.append((p, "load", time.monotonic()))
                    body = (PAGE % (p, "#cfe8ff" if p == "alpha" else "#fff3c4" if p.startswith("guard") else "#d9f2d0", json.dumps(p))).encode()
                self.send_response(200); self.send_header("content-type", "text/html"); self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)
        self.http = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); self.port = self.http.server_port
        threading.Thread(target=self.http.serve_forever, daemon=True).start()
        conf = ["output * mode 1280x800 position 0 0 scale 1", "xwayland disable", "default_border none", "focus_follows_mouse no", "seat seat0 fallback true"]
        conf += [f"seat seat{i} fallback false" for i in range(1, seats)]
        (self.rt / "c").write_text("\n".join(conf) + "\n")
        env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY", "SWAYSOCK")}
        env.update(XDG_RUNTIME_DIR=str(self.rt), WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", WLR_RENDERER="pixman")
        self.procs = [subprocess.Popen(["sway", "-c", str(self.rt / "c")], env=env, stdout=open(self.out / "sway.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)]
        self.wait(lambda: any(self.rt.glob("wayland-?")) and any(self.rt.glob("sway-ipc*")), 10, "sway")
        self.disp = str(next(p for p in self.rt.glob("wayland-?")))
        self.env = {**env, "WAYLAND_DISPLAY": os.path.basename(self.disp), "SWAYSOCK": str(next(self.rt.glob("sway-ipc*"))), "XDG_SESSION_TYPE": "wayland", "HOME": str(self.dir)}
        time.sleep(.4)
        self.app, self.film = app, film
    def seat(self, i): return Seat(self.disp, i)
    def addseat(self, i): subprocess.run(["swaymsg", f"seat seat{i} fallback false"], env=self.env, check=True, stdout=subprocess.DEVNULL); time.sleep(.4)
    def launch(self, extra_env={}, args=()):
        d = self.dir / "p"; d.mkdir(mode=0o700)
        shutil.copy(ROOT / "session.json", d / "session.json")
        for n, t in getattr(self, "extra", {}).items(): (d / n).write_text(t)
        if self.film: self.procs.append(subprocess.Popen(["wf-recorder", "-D", "-r", "60", "-c", "libx264", "-x", "yuv420p", "-p", "preset=ultrafast", "-f", str(self.out / "film.mp4")], env=self.env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True))
        env = {**self.env, "ARDIA_BACKGROUND": "1", "ARDIA_DATA_DIR": str(d), "RUST_LOG": "info", "RUST_BACKTRACE": "1", **extra_env}
        self.ardia = subprocess.Popen([str(ROOT / "app" / self.app / "bin/ardia"), "--no-sandbox", *args], env=env, stdout=open(self.out / "ardia.log", "w"), stderr=subprocess.STDOUT, start_new_session=True)
        self.procs.append(self.ardia); self.sock = d / "ArdiaControl.sock"
        self.wait(self.sock.exists, 40, "control socket"); self.wait(lambda: self.call("status").get("result", {}).get("started"), 20, "start")
    def call(self, method, **params):
        s = socket.socket(socket.AF_UNIX); s.settimeout(8); s.connect(str(self.sock))
        s.sendall((json.dumps({"id": 1, "method": method, "params": params}) + "\n").encode()); b = b""
        while b"\n" not in b:
            r = s.recv(65536)
            if not r: break
            b += r
        return json.loads(b or b"{}")
    def tabs(self): return self.call("list_tabs").get("result", [])
    def url(self, p): return f"http://127.0.0.1:{self.port}/{p}"
    def open(self, p):
        r = self.call("new_tab", url=self.url(p)); self.wait(lambda: self.count(p, "load"), 35, p); time.sleep(.8); return r.get("result", {}).get("tab")
    def count(self, p, w, since=0): return sum(1 for a, b, t in self.logs if a == p and b == w and t >= since)
    def wait(self, f, limit, what):
        end = time.monotonic() + limit
        while time.monotonic() < end:
            try:
                if f(): return True
            except (OSError, ValueError): pass
            time.sleep(.05)
        raise TimeoutError(what)
    def shot(self, n): subprocess.run(["grim", str(self.out / f"{n}.png")], env=self.env)
    def close(self):
        for p in reversed(self.procs):
            try: os.killpg(p.pid, signal.SIGINT if p.args[0] == "wf-recorder" else signal.SIGTERM)
            except ProcessLookupError: pass
            try: p.wait(4)
            except subprocess.TimeoutExpired: os.killpg(p.pid, signal.SIGKILL)
        self.http.shutdown(); shutil.rmtree(self.rt, ignore_errors=True)
