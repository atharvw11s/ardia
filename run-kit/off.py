import sys
def swap(p, a, b):
    s = open(p).read()
    assert s.count(a) == 1, (p, s.count(a), a)
    open(p, "w").write(s.replace(a, b))
what = sys.argv[1]
if what == "a guess counts as the row's own icon":
    swap("crates/ardia-app/src/page_icons.rs", ".is_none_or(|address| address == DataIconThemes::key(icon))", ".is_none_or(|address| address == DataIconThemes::key(icon) || true)")
elif what == "the pin takes any page's icon":
    swap("crates/ardia-state/src/tabs/pins.rs", "&& !crate::shared_hosts::same_app(home, &self.url)", "&& !(crate::shared_hosts::same_app(home, &self.url) || true)")
elif what == "the tile ignores the other app":
    swap("crates/ardia-ui/src/primitives/favicon/pinned_site_icons.rs", "let in_another_app = !away && !same_app(pinned, &tab.url);", "let in_another_app = !away && !same_app(pinned, &tab.url) && false;")
else:
    raise SystemExit(what)
