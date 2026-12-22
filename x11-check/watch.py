import select, sys, time
from Xlib import X, display, error

MODES = ["Normal", "Grab", "Ungrab", "WhileGrabbed"]
DETAILS = ["Ancestor", "Virtual", "Inferior", "Nonlinear", "NonlinearVirtual", "Pointer", "PointerRoot", "None"]
there = display.Display()
there.set_error_handler(lambda *_: None)
began = time.monotonic()
number = 0


def children(window):
    try:
        return window.query_tree().children
    except error.XError:
        return []


def area(window):
    try:
        shape = window.get_geometry()
        return shape.width * shape.height if window.get_attributes().map_state == X.IsViewable else 0
    except error.XError:
        return 0


def find():
    pages = [(area(page), top, page) for top in children(there.screen().root) for host in children(top) for page in children(host)]
    size, top, page = max(pages, key=lambda found: found[0], default=(0, None, None))
    if not size:
        return {}
    names = {top.id: "A", page.id: "C"}
    for child in children(top):
        shape = child.get_geometry()
        if child.get_attributes().win_class == X.InputOnly and (shape.width, shape.height) == (1, 1):
            names[child.id] = "B"
    return names


def focus():
    held = there.get_input_focus().focus
    held = getattr(held, "id", held)
    return {0: "nobody", 1: "PointerRoot"}.get(held) or names.get(held, f"other {held:#x}")


def say(text):
    global number
    number += 1
    print(f"{number:4} {int((time.monotonic() - began) * 1000):6} ms  {text}", flush=True)


mode = sys.argv[1]
if mode == "plain":
    window = there.screen().root.create_window(0, 0, 600, 400, 0, there.screen().root_depth, X.InputOutput, X.CopyFromParent, background_pixel=0xFFFFFF)
    window.set_wm_class("plain", "plain")
    window.set_wm_name("plain")
    names = {window.id: "D"}
else:
    names = find()
    for _ in range(50):
        if names:
            break
        time.sleep(0.1)
        names = find()
for ident in names:
    there.create_resource_object("window", ident).change_attributes(event_mask=X.FocusChangeMask | X.KeyPressMask | X.KeyReleaseMask)
if mode == "plain":
    window.map()
there.sync()
say("watching " + " ".join(sorted(names.values())) + f", focus on {focus()}")
while True:
    for _ in range(min(there.pending_events(), 100)):
        event = there.next_event()
        kind = {X.FocusIn: "FocusIn", X.FocusOut: "FocusOut", X.KeyPress: "KeyPress", X.KeyRelease: "KeyRelease"}.get(event.type)
        if not kind:
            continue
        where = names.get(event.window.id, "?")
        if "Focus" in kind:
            say(f"{kind:10} {where} mode={MODES[event.mode]} detail={DETAILS[event.detail]} serial={event.sequence_number} focus now {focus()}")
        else:
            say(f"{kind:10} {where} code={event.detail} serial={event.sequence_number} server time {event.time}")
    ready, _, _ = select.select([there.fileno(), sys.stdin], [], [], 0 if there.pending_events() else 1)
    if sys.stdin in ready:
        line = sys.stdin.readline()
        if not line:
            break
        say(f"---- {line.strip()}, focus on {focus()}")
