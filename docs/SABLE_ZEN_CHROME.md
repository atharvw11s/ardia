# Sable on Ardia — Zen-exact chrome targets (Chromium)

This repo is a **fork of [ardia-browser/ardia](https://github.com/ardia-browser/ardia)** (open Chromium + GPUI shell).

Goal: **Zen Browser sidebar feel on Chromium** — tab spacing, radii, compact, glass — not Electron.

Zen is MPL-2.0 ([zen-browser/desktop](https://github.com/zen-browser/desktop)). Values below are measured from Zen’s public CSS (`src/zen/tabs/zen-tabs/vertical-tabs.css`, `src/zen/compact-mode/sidebar.inc.css`, `src/zen/common/styles/zen-tokens.css`). Re-implement in Ardia’s GPUI tokens / theme metrics; do not paste Zen’s CSS wholesale into Chromium.

## Exact layout numbers (Zen → implement here)

| Token / behavior | Zen value |
|------------------|-----------|
| Toolbox outer padding | **5px** (Windows/Linux), **6px** (macOS) |
| Tab vertical margin (`--tab-margin-block`) | **2px** |
| Tab background border-radius | **14px** (`--border-radius-medium`) |
| Tab radius token (`--tab-border-radius`) | **8px** |
| Favicon corner radius | **4px** (`--zen-border-radius-4`) |
| Glance nested tab radius | **8px** background, content pad **5px** inline |
| Glance nested size | **24×24** min; essential glance **34px** wide, **16px** min height |
| Context line width | **3px** |
| Pinned separator block height | **22px** (`--zen-size-22`); hairline **1px** |
| Compact max toolbox width | **62px** |
| Compact edge float gap | `element-separation` (typically **~8–10px**) |
| Compact show transition | **~0.15s** hide / **0.25s** reveal (Zen spring curve) |
| Active tab scale | slight scale + **0.01deg** rotate (GPU crisp) |
| Icon press scale | **0.97** |
| Space scale | 2, 3, 4, 5, 5.5, 6… px (`--zen-space-*`) |
| Floating urlbar height (single toolbar) | **36px** |

## Behavior parity checklist

1. **Expanded sidebar** — glass/acrylic path; page can show through; tabs list with **2px** vertical gap and **14px** pill backgrounds.  
2. **Compact** — strip ~**62px**; **no** Electron-style shrink-to-nothing; edge hover / Ctrl+S style reveal like Zen; more solid in compact (Zen often drops full acrylic on floating compact bars).  
3. **Resizable** — drag splitter; persist width (Zen `--zen-sidebar-width`).  
4. **New tab** — **floating center** command/omnibox; **not** a full NTP row that owns the sidebar.  
5. **Essentials** — icon grid; glance chip on essential uses **34px** collapsed width style.  
6. **Context menu** — translucent panel (glass), not opaque system menu only.

## Where to change code in this fork

| Area | Paths (upstream Ardia layout) |
|------|-------------------------------|
| Sidebar strip geometry | `crates/ardia-ui/src/sidebar/` (`strip_layout.rs`, tab rows, search) |
| Radius / space tokens | `crates/ardia-ui/src/primitives/tokens/` + `ardia_theme` |
| Theme plugin metrics | `crates/ardia-app/src/plugins/v3/host/theme.rs` — supports `metrics.rowHeight`, `rowGap`, `sidebarWidth`, `radius`, `glass.intensity` |
| Glass | `crates/ardia-ui/src/primitives/glass*.rs` |
| Engine / Chromium | `engine/` + prebuilt ArdiaCore (see upstream README) |

### Suggested theme metrics override (starting point)

```json
{
  "mode": "dark",
  "metrics": {
    "rowGap": 2,
    "rowHeight": 36,
    "sidebarWidth": 244,
    "radius": {
      "tab": 14,
      "control": 8,
      "favicon": 4
    }
  },
  "glass": {
    "intensity": 0.85
  },
  "spacingScale": 1
}
```

Tune against a side-by-side Zen window until spacing and pill radii match pixel-for-pixel.

## Build reality

- Desktop shell: **Rust + GPUI**; UI is **not** Electron.  
- Engine: patched **Chromium** (ArdiaCore), often **downloaded prebuilt** (~100MB+).  
- macOS local build needs Xcode + pinned Rust (upstream README).  
- Windows: upstream ships installers; full self-build needs their Windows pipeline / engine archives.  
- **GitHub Codespaces** can edit this tree; full Windows Chromium engine link may still need a fat runner or prebuilt engine fetch.

```bash
git clone https://github.com/atharvw11s/ardia.git
cd ardia
# follow upstream README for pnpm / rust / engine fetch
```

## License note

- Ardia: GPLv3 app + Apache-2.0 for many own files; Chromium/third_party under NOTICE.  
- Zen tokens documented here for **behavioral parity**; keep MPL attribution if you vendor any Zen-derived text files.  
- Arc/Dia remain proprietary — behavior reference only.

## Status

- [x] Fork created: `atharvw11s/ardia`  
- [x] Zen metric sheet committed  
- [x] Map metrics into GPUI tab row + radius constants (`ROW_GAP=2`, `ROW_RADIUS=14`, capsule row radius, compact control radius 8)  
- [x] Floating center new-tab defaults (`newTabOpens=commandBar`, `newTabCommandBar=compact`)  
- [ ] Compact 62px + edge reveal (Ardia already auto-hides; full Zen overlay still open)  
- [ ] Windows smoke build / release under Sable branding  

### Applied source defaults (this fork)

| File | Change |
|------|--------|
| `crates/ardia-theme/src/layout.rs` | `ROW_RADIUS=14`, `ROW_GAP=2`, `row_radius = min(capsule(h), 14)`, compact toolbar radii use `CONTROL` (8) without 0.5 scale |
| `crates/ardia-theme/src/theme_look.rs` | stock metrics alias sidebar constants |
| `crates/ardia-state/src/settings.rs` | default new tab = command bar (compact) |
| `crates/ardia-ui/src/onboarding/mock.rs` | `ROW_PITCH=36` |
