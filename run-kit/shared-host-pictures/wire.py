import shutil, sys
from pathlib import Path
kit = Path(sys.argv[1]); shots = Path("crates/ardia-ui/tests/shots"); mod = shots / "mod.rs"
def swap(text, a, b):
    assert text.count(a) == 1, (text.count(a), a)
    return text.replace(a, b)
text = mod.read_text()
text = swap(text, "mod sidebar;\n", "mod shared_host_icons;\nmod sidebar;\n")
text = swap(text, '        (\n            "sleeping-tabs",', '        (\n            "shared-host-icons",\n            shared_host_icons::shoot_the_icons_of_several_apps_on_one_host,\n        ),\n        (\n            "sleeping-tabs",')
mod.write_text(text)
scene = (kit / "shared_host_icons.rs").read_text()
if "fn set_page_favicon_address" not in Path("crates/ardia-ui/src/mock/site_icons.rs").read_text() if Path("crates/ardia-ui/src/mock/site_icons.rs").exists() else True:
    scene = "#![allow(unused_variables)]\n" + scene.replace("    host.set_page_favicon_address(page, icon);\n", "")
(shots / "shared_host_icons.rs").write_text(scene)
