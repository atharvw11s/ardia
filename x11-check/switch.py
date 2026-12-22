import os, subprocess, sys, time
from Xlib import X, display, error
from Xlib.protocol import event

there = display.Display()
there.set_error_handler(lambda *_: None)
root = there.screen().root


def listed(name):
    found = root.get_full_property(there.intern_atom(name), X.AnyPropertyType)
    return list(found.value) if found else []


def area(window):
    try:
        shape = window.get_geometry()
        return shape.width * shape.height if window.get_attributes().map_state == X.IsViewable else 0
    except error.XError:
        return 0


def held_by(target):
    held = there.get_input_focus().focus
    for _ in range(12):
        if not hasattr(held, "id") or held.id == root.id:
            return False
        if held.id == target.id:
            return True
        try:
            held = held.query_tree().parent
        except error.XError:
            return False
    return False


def activate(target):
    if os.environ.get("SWAYSOCK"):
        subprocess.run(["swaymsg", f"[id={target.id}] focus"], check=True, capture_output=True, timeout=10)
    elif listed("_NET_SUPPORTING_WM_CHECK"):
        ask = event.ClientMessage(window=target, client_type=there.intern_atom("_NET_ACTIVE_WINDOW"), data=(32, [2, X.CurrentTime, 0, 0, 0]))
        root.send_event(ask, event_mask=X.SubstructureRedirectMask | X.SubstructureNotifyMask)
    else:
        target.raise_window()
        target.set_input_focus(X.RevertToParent, X.CurrentTime)
    there.sync()


clients = [there.create_resource_object("window", ident) for ident in listed("_NET_CLIENT_LIST")] or root.query_tree().children
app = max(clients, key=area)
other = root.create_window(700, 600, 300, 200, 0, there.screen().root_depth, X.InputOutput, X.CopyFromParent, background_pixel=0xFFFFFF)
other.set_wm_class("plain", "plain")
other.set_wm_name("plain")
other.map()
there.sync()
for _ in range(100):
    if area(other):
        break
    time.sleep(0.05)
print("ready", flush=True)
for line in sys.stdin:
    target = {"away": other, "back": app}[line.strip()]
    activate(target)
    for _ in range(60):
        if held_by(target):
            break
        time.sleep(0.05)
    print("done" if held_by(target) else f"no: the focus isn't in {line.strip()}", flush=True)
