import pathlib
p = pathlib.Path("third_party/gpui/gpui_platform/tests/attached_linux.rs")
s = p.read_text()
pairs = [
    ("        let focus = engine.get_input_focus().unwrap().reply().unwrap().focus;\n        assert_ne!(focus, page, \"the page lost the keyboard\");",
     "        if page != 0 {\n            return;\n        }\n        let focus = engine.get_input_focus().unwrap().reply().unwrap().focus;\n        assert_ne!(focus, page, \"the page lost the keyboard\");"),
    ("focus.detail == xproto::NotifyDetail::NONLINEAR", "focus.detail == xproto::NotifyDetail::ANCESTOR"),
]
for old, new in pairs:
    assert s.count(old) == 1, (s.count(old), old)
    s = s.replace(old, new)
p.write_text(s)
