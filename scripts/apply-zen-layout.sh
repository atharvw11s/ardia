#!/usr/bin/env bash
# Apply Zen vertical-tab metrics on top of upstream layout.rs
set -euo pipefail
ROOT="$(git rev-parse --show-toplevel)"
cd "$ROOT"
LAYOUT="$ROOT/crates/ardia-theme/src/layout.rs"

# Restore from upstream if PLACEHOLDER
if ! grep -q 'pub const ROW_RADIUS' "$LAYOUT" 2>/dev/null || grep -q 'PLACEHOLDER' "$LAYOUT"; then
  echo "Fetching upstream layout.rs..."
  curl -fsSL "https://raw.githubusercontent.com/ardia-browser/ardia/main/crates/ardia-theme/src/layout.rs" -o "$LAYOUT"
fi

python3 - <<'PY'
from pathlib import Path
p = Path("crates/ardia-theme/src/layout.rs")
text = p.read_text()

old = """    pub const ROW_RADIUS: f32 = 10.0;
    pub const PINNED_TILE_RADIUS: f32 = ROW_RADIUS;
    pub const PINNED_RESTING_HAIRLINE: f32 = 0.5;
    pub const ROW_HEIGHT: f32 = 34.0;
    pub const ROW_GAP: f32 = 3.0;
    pub const ROW_PITCH: f32 = ROW_HEIGHT + ROW_GAP;"""
new = """    // Zen vertical-tabs: --border-radius-medium 14px, --tab-margin-block 2px
    pub const ROW_RADIUS: f32 = 14.0;
    pub const PINNED_TILE_RADIUS: f32 = ROW_RADIUS;
    pub const PINNED_RESTING_HAIRLINE: f32 = 0.5;
    pub const ROW_HEIGHT: f32 = 34.0;
    pub const ROW_GAP: f32 = 2.0;
    pub const ROW_PITCH: f32 = ROW_HEIGHT + ROW_GAP;"""
if old in text:
    text = text.replace(old, new, 1)
    print("OK: ROW_RADIUS/GAP")
else:
    print("SKIP or already: ROW_RADIUS/GAP")

old = """    pub fn row_radius(height: f32) -> f32 {
        (height / 3.0).min(ROW_RADIUS)
    }"""
new = """    pub fn row_radius(height: f32) -> f32 {
        // Zen tab pills are near-capsule; keep max at ROW_RADIUS (14)
        crate::tokens::capsule(height).min(ROW_RADIUS)
    }"""
if old in text:
    text = text.replace(old, new, 1)
    print("OK: row_radius")
else:
    print("SKIP or already: row_radius")

old = """        let scale = if compact { 0.5 } else { 1.0 };"""
new = """        // Zen: keep control-scale radii in compact (no 0.5 shrink)
        let scale = 1.0;"""
if old in text:
    text = text.replace(old, new, 1)
    print("OK: themed_row scale")
else:
    print("SKIP or already: themed_row scale")

p.write_text(text)
print("Wrote", p)
PY

# theme_look aliases
python3 - <<'PY'
from pathlib import Path
p = Path("crates/ardia-theme/src/theme_look.rs")
text = p.read_text()
old = """pub const ROW_HEIGHT: f32 = 34.0;
pub const ROW_GAP: f32 = 3.0;
pub const PINNED_HEIGHT: f32 = 41.0;"""
new = """pub const ROW_HEIGHT: f32 = crate::layout::sidebar::ROW_HEIGHT;
pub const ROW_GAP: f32 = crate::layout::sidebar::ROW_GAP;
pub const PINNED_HEIGHT: f32 = crate::layout::sidebar::PINNED_TILE_HEIGHT;"""
if old in text:
    p.write_text(text.replace(old, new, 1))
    print("OK: theme_look")
else:
    print("SKIP: theme_look")
PY

# settings defaults
python3 - <<'PY'
from pathlib import Path
p = Path("crates/ardia-state/src/settings.rs")
text = p.read_text()
reps = [
 ('string_enum!(NewTabOpens { Page = "page", CommandBar = "commandBar" } default Page);',
  'string_enum!(NewTabOpens { Page = "page", CommandBar = "commandBar" } default CommandBar);'),
 ('string_enum!(NewTabCommandBar { Expanded = "expanded", Compact = "compact" } default Expanded);',
  'string_enum!(NewTabCommandBar { Expanded = "expanded", Compact = "compact" } default Compact);'),
 ('new_tab_opens: "newTabOpens" => NewTabOpens = NewTabOpens::Page, any, true;',
  'new_tab_opens: "newTabOpens" => NewTabOpens = NewTabOpens::CommandBar, any, true;'),
 ('new_tab_command_bar: "newTabCommandBar" => NewTabCommandBar = NewTabCommandBar::Expanded, any, true;',
  'new_tab_command_bar: "newTabCommandBar" => NewTabCommandBar = NewTabCommandBar::Compact, any, true;'),
]
for o,n in reps:
    if o in text:
        text = text.replace(o,n,1)
        print("OK settings:", n[:60])
p.write_text(text)
PY

# mock pitch
sed -i 's/pub const ROW_PITCH: f32 = 37.0;/pub const ROW_PITCH: f32 = 36.0;/' crates/ardia-ui/src/onboarding/mock.rs || true

echo "Done. Review git diff, commit, then build."
