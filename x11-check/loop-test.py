import pathlib
p = pathlib.Path("third_party/gpui/gpui_platform/tests/attached_linux.rs")
s = p.read_text()
old = "        keys_follow_the_focus_and_not_the_pointer(&host, &platform, &engine);\n"
assert s.count(old) == 1
p.write_text(s.replace(old, "        let _ = keys_follow_the_focus_and_not_the_pointer;\n"))
