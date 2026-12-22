import pathlib
p = pathlib.Path("third_party/gpui/gpui_linux/src/fast/x11_focus.rs")
s = p.read_text()
old = "now.saturating_sub(u64::from(age)) < self.taken_at.get()"
assert s.count(old) == 1
p.write_text(s.replace(old, old + ".min(0)"))
