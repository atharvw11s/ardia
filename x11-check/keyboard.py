import os, socket, struct, subprocess, sys, tempfile, time

CODES = {"Escape": 1, "t": 20, "f": 33, "a": 30, "l": 38, "c": 46, "b": 48}
CONTROL, CONTROL_MASK = 29, 4


class Compositor:
    def __init__(self, path):
        self.line = socket.socket(socket.AF_UNIX)
        self.line.settimeout(10)
        self.line.connect(path)
        self.last, self.data, self.globals = 1, b"", {}

    def new(self):
        self.last += 1
        return self.last

    def send(self, target, opcode, body=b"", fds=()):
        message = struct.pack("<II", target, (len(body) + 8) << 16 | opcode) + body
        if fds:
            socket.send_fds(self.line, [message], list(fds))
        else:
            self.line.sendall(message)

    def roundtrip(self):
        callback = self.new()
        self.send(1, 0, struct.pack("<I", callback))
        while True:
            while len(self.data) < 8 or len(self.data) < struct.unpack_from("<I", self.data, 4)[0] >> 16:
                chunk = self.line.recv(65536)
                if not chunk:
                    raise SystemExit("the compositor hung up")
                self.data += chunk
            target, word = struct.unpack_from("<II", self.data)
            body, self.data = self.data[8:word >> 16], self.data[word >> 16:]
            opcode = word & 0xFFFF
            if target == 1 and opcode == 0:
                raise SystemExit(f"the compositor refused: {body!r}")
            if target == self.registry and opcode == 0:
                name, length = struct.unpack_from("<II", body)
                text = body[8:8 + length - 1].decode()
                self.globals.setdefault(text, name)
            if target == callback:
                return

    def text(self, value):
        raw = value.encode() + b"\0"
        return struct.pack("<I", len(raw)) + raw + b"\0" * (-len(raw) % 4)

    def bind(self, interface):
        made = self.new()
        self.send(self.registry, 0, struct.pack("<I", self.globals[interface]) + self.text(interface) + struct.pack("<II", 1, made))
        return made


def main():
    keymap = subprocess.run(["xkbcli", "compile-keymap", "--layout", "us"], check=True, capture_output=True).stdout + b"\0"
    there = Compositor(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))
    there.registry = there.new()
    there.send(1, 1, struct.pack("<I", there.registry))
    there.roundtrip()
    seat, manager, keyboard = there.bind("wl_seat"), there.bind("zwp_virtual_keyboard_manager_v1"), there.new()
    there.send(manager, 0, struct.pack("<II", seat, keyboard))
    with tempfile.TemporaryFile() as shared:
        shared.write(keymap)
        shared.flush()
        there.send(keyboard, 0, struct.pack("<II", 1, len(keymap)), [shared.fileno()])
        there.roundtrip()
    began = time.monotonic()

    def key(code, down):
        there.send(keyboard, 1, struct.pack("<III", int((time.monotonic() - began) * 1000), code, int(down)))
        there.roundtrip()
        time.sleep(0.03)

    def modifiers(mask):
        there.send(keyboard, 2, struct.pack("<IIII", mask, 0, 0, 0))

    print("ready", flush=True)
    for line in sys.stdin:
        *held, name = line.strip().split("+")
        if held:
            key(CONTROL, True)
            modifiers(CONTROL_MASK)
        key(CODES[name], True)
        key(CODES[name], False)
        if held:
            key(CONTROL, False)
            modifiers(0)
            there.roundtrip()
        print("done", flush=True)


main()
