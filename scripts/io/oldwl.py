import os, re, socket, struct, threading
def serve(real, path, version, hide=()):
    pat = re.compile(re.escape(struct.pack("<I", 14) + b"wl_compositor\0\0\0") + rb"(....)", re.S); seen = {"capped": 0, "hidden": 0}
    def cap(m):
        v = struct.unpack("<I", m.group(1))[0]
        if v <= version: return m.group(0)
        seen["capped"] += 1; return m.group(0)[:-4] + struct.pack("<I", version)
    def pump(a, b, down):
        try:
            while True:
                data, fds, _, _ = socket.recv_fds(a, 65536, 64)
                if not data: break
                if down:
                    data = pat.sub(cap, data)
                    for h in hide:
                        if h in data: seen["hidden"] += 1; data = data.replace(h, b"zz" + h[2:])
                n = socket.send_fds(b, [data], fds) if fds else b.send(data)
                for f in fds: os.close(f)
                if n < len(data): b.sendall(data[n:])
        except OSError: pass
        for s in (a, b):
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass
    L = socket.socket(socket.AF_UNIX); L.bind(str(path)); L.listen(16)
    def loop():
        while True:
            c, _ = L.accept(); r = socket.socket(socket.AF_UNIX); r.connect(str(real))
            for a, b, d in ((c, r, False), (r, c, True)): threading.Thread(target=pump, args=(a, b, d), daemon=True).start()
    threading.Thread(target=loop, daemon=True).start(); return seen
