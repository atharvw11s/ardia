import select, sys, time
from Xlib import X, display, error

there = display.Display()
there.set_error_handler(lambda *_: None)
root = there.screen().root
WATCH = X.SubstructureNotifyMask | X.FocusChangeMask
KINDS = {X.MapNotify: "map", X.UnmapNotify: "unmap", X.DestroyNotify: "destroy"}
STATES = ["unmapped", "unviewable", "viewable"]
known, steps = {root.id: None}, []
began = time.monotonic()


def note(kind, ident, parent=None):
    if steps and steps[-1][2:] == (kind, ident, parent):
        return
    steps.append((len(steps) + 1, int((time.monotonic() - began) * 1000), kind, ident, parent))


def adopt(window, parent):
    if window.id in known:
        return
    known[window.id] = parent
    note("create", window.id, parent)
    window.change_attributes(event_mask=WATCH)
    try:
        for child in window.query_tree().children:
            adopt(child, window.id)
    except error.XError:
        pass


def hear():
    while there.pending_events():
        event = there.next_event()
        if event.type == X.CreateNotify:
            adopt(event.window, event.parent.id)
        elif event.type == X.ReparentNotify:
            known[event.window.id] = event.parent.id
            note("reparent", event.window.id, event.parent.id)
        elif event.type in KINDS:
            note(KINDS[event.type], event.window.id)
        elif event.type == X.FocusIn and event.detail != X.NotifyPointer:
            note("focus", event.window.id)
        elif event.type == X.FocusOut and event.detail != X.NotifyPointer:
            note("unfocus", event.window.id)


def look(ident):
    window = there.create_resource_object("window", ident)
    try:
        shape, more = window.get_geometry(), window.get_attributes()
        parent = window.query_tree().parent
        return shape, more, getattr(parent, "id", parent)
    except error.XError:
        return None


def named():
    names, pages = {root.id: "root"}, []
    for _, _, kind, ident, parent in steps:
        if kind == "reparent" and parent != root.id and known.get(known.get(parent)) == root.id:
            pages = [page for page in pages if page != ident] + [ident]
    for number, page in enumerate(reversed(pages)):
        mark = "" if number == 0 else str(number + 1)
        host = known.get(page)
        names.setdefault(page, "C" + mark)
        names.setdefault(host, "H" + mark)
        names.setdefault(known.get(host), "A" if number == 0 else "A" + mark)
    for ident, parent in known.items():
        if names.get(parent, "").startswith("A") and ident not in names:
            found = look(ident)
            if found and found[1].win_class == X.InputOnly and (found[0].width, found[0].height) == (1, 1):
                names[ident] = "B"
    return names


def order(names):
    first = {}
    for number, at, kind, ident, parent in steps:
        if ident in names and ident != root.id:
            first.setdefault((kind, names[ident]), f"#{number} {at}ms {kind} {names[ident]}" + (f" into {names.get(parent, hex(parent))}" if kind == "reparent" else ""))
    counts = {name: sum(1 for step in steps if step[2] == "focus" and names.get(step[3]) == name) for name in sorted(set(names.values())) if name != "root"}
    return "; ".join(first.values()) + "; focus times " + " ".join(f"{name}={count}" for name, count in counts.items())


def state(names):
    held = there.get_input_focus().focus
    held = getattr(held, "id", held)
    said = [f"focus on {names.get(held, hex(held))}"]
    for ident, name in names.items():
        found = look(ident) if ident else None
        if name == "root":
            continue
        if not found:
            said.append(f"{name} gone")
            continue
        shape, more, parent = found
        said.append(f"{name} {hex(ident)} {STATES[more.map_state]} in {names.get(parent, hex(parent))} {shape.width}x{shape.height}+{shape.x}+{shape.y}")
    others = [child.id for child in root.query_tree().children if child.id not in names]
    for ident in others:
        found = look(ident)
        if found:
            said.append(f"other {hex(ident)} {STATES[found[1].map_state]} {found[0].width}x{found[0].height}")
    return "; ".join(said)


root.change_attributes(event_mask=X.SubstructureNotifyMask)
for child in root.query_tree().children:
    adopt(child, root.id)
there.sync()
print("ready", flush=True)
while True:
    hear()
    ready, _, _ = select.select([there.fileno(), sys.stdin], [], [], 0 if there.pending_events() else 1)
    if sys.stdin not in ready:
        continue
    line = sys.stdin.readline().strip()
    if not line:
        break
    there.sync()
    hear()
    if line == "launch":
        began = time.monotonic()
        print("launch", flush=True)
    elif line == "all":
        names = named()
        print("all " + " | ".join(f"#{n} {at}ms {kind} {names.get(ident, hex(ident))}" + (f" into {names.get(parent, hex(parent))}" if parent else "") for n, at, kind, ident, parent in steps[-400:]), flush=True)
    else:
        print(f"{line} " + {"order": order, "state": state}[line](named()), flush=True)
