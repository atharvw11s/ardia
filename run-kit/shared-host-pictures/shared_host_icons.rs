use super::*;
use ardia_state::PageUpdate;
use ardia_state::model::TabPin;
use ardia_ui::primitives::favicon::favicon_from_rgba;
use gpui::RenderImage;
use image::RgbaImage;

type Paint = fn(f32, f32) -> [u8; 4];

const SHEET_ICON: &str = "https://static.example/sheet.png";
const DOCUMENT_ICON: &str = "https://static.example/document.png";
const NOT_STORED: &str = "https://static.example/not-stored.png";
const PLAIN_ICON: &str = "https://chat.example/plain.png";
const UNREAD_ICON: &str = "https://chat.example/unread.png";
const SIGN_IN_ICON: &str = "https://accounts.example/icon.png";

const ROWS: [&str; 5] = [
    "awake",
    "asleep-same-icon",
    "asleep-no-address",
    "asleep-guess-only",
    "asleep-wrong-guess",
];
const TILES: [&str; 6] = [
    "document-open",
    "unread-badge",
    "asleep-same-icon",
    "back-on-the-sheet",
    "signed-out",
    "asleep-wrong-guess",
];

fn sheet_of_paper(x: f32, y: f32, inside: impl Fn(f32, f32) -> bool, ink: [u8; 4]) -> [u8; 4] {
    if (x - 0.5).abs() > 0.36 || (y - 0.5).abs() > 0.46 {
        [0, 0, 0, 0]
    } else if inside(x, y) {
        [255, 255, 255, 255]
    } else {
        ink
    }
}

fn letterhead(x: f32, y: f32) -> [u8; 4] {
    let line = (x - 0.5).abs() < 0.22
        && [0.35, 0.5, 0.65]
            .iter()
            .any(|at: &f32| (y - *at).abs() < 0.035);
    sheet_of_paper(x, y, |_, _| line, [66, 133, 244, 255])
}

fn grid(x: f32, y: f32) -> [u8; 4] {
    let table = (x - 0.5).abs() < 0.22 && (y - 0.5).abs() < 0.2;
    let gap = (x - 0.5).abs() < 0.03 || (y - 0.5).abs() < 0.03;
    sheet_of_paper(x, y, |_, _| table && !gap, [52, 168, 83, 255])
}

fn raster(paint: Paint, side: u32) -> RgbaImage {
    let large = RgbaImage::from_fn(256, 256, |x, y| {
        image::Rgba(paint((x as f32 + 0.5) / 256., (y as f32 + 0.5) / 256.))
    });
    image::imageops::resize(&large, side, side, image::imageops::FilterType::Lanczos3)
}

fn drawing(paint: Paint, side: u32) -> Arc<RenderImage> {
    favicon_from_rgba(raster(paint, side))
}

fn badge(x: f32, y: f32) -> [u8; 4] {
    if (x - 0.75).powi(2) + (y - 0.25).powi(2) < 0.05 {
        [217, 48, 37, 255]
    } else {
        plain(x, y)
    }
}

fn plain(x: f32, y: f32) -> [u8; 4] {
    if (x - 0.5).powi(2) + (y - 0.5).powi(2) < 0.16 {
        [97, 31, 105, 255]
    } else {
        [0, 0, 0, 0]
    }
}

fn door(x: f32, y: f32) -> [u8; 4] {
    if (x - 0.5).abs() < 0.3 && (y - 0.5).abs() < 0.42 {
        [234, 134, 0, 255]
    } else {
        [0, 0, 0, 0]
    }
}

fn sheet(kind: &str, name: &str) -> String {
    format!("https://docs.google.com/spreadsheets/d/{kind}-{name}/edit")
}

fn opened(host: &MockUiHost, window: &WindowId, title: &str, url: &str) -> TabId {
    let tab = NewTab {
        url: Some(url.to_owned()),
        background: true,
        ..NewTab::default()
    };
    let made = host.store().dispatch(Action::NewTab {
        window: window.clone(),
        tab,
    });
    let tab = made.expect("a new tab").tab.expect("a tab id");
    report(
        host,
        &tab,
        PageUpdate {
            title: Some(title.to_owned()),
            ..Default::default()
        },
    );
    tab
}

fn report(host: &MockUiHost, tab: &TabId, update: PageUpdate) {
    host.dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update,
    });
}

fn shows(host: &MockUiHost, tab: &TabId, url: &str, icon: &str) {
    report(
        host,
        tab,
        PageUpdate {
            url: Some(url.to_owned()),
            ..Default::default()
        },
    );
    report(
        host,
        tab,
        PageUpdate {
            favicon: Some(Some(icon.to_owned())),
            ..Default::default()
        },
    );
}

fn chromium_answers(host: &MockUiHost, page: &str, paint: Paint, icon: &str) {
    host.set_page_favicon(page, drawing(paint, 32));
    host.set_page_favicon_address(page, icon);
}

fn sleeps(host: &MockUiHost, tab: &TabId) {
    host.dispatch(Action::SleepTabs {
        tabs: vec![tab.clone()],
    });
}

fn row(host: &MockUiHost, window: &WindowId, name: &str) -> TabId {
    let page = sheet("row", name);
    let tab = opened(host, window, name, &page);
    match name {
        "awake" => {
            shows(host, &tab, &page, SHEET_ICON);
            report(
                host,
                &tab,
                PageUpdate {
                    engine_tab_id: Some(Some(format!("engine-{name}"))),
                    ..Default::default()
                },
            );
            return tab;
        }
        "asleep-same-icon" => {
            shows(host, &tab, &page, SHEET_ICON);
            chromium_answers(host, &page, grid, SHEET_ICON);
        }
        "asleep-no-address" => chromium_answers(host, &page, letterhead, DOCUMENT_ICON),
        "asleep-guess-only" => {
            shows(host, &tab, &page, NOT_STORED);
            chromium_answers(host, &page, letterhead, DOCUMENT_ICON);
        }
        "asleep-wrong-guess" => {
            shows(host, &tab, &page, SHEET_ICON);
            chromium_answers(host, &page, letterhead, DOCUMENT_ICON);
        }
        _ => unreachable!("{name}"),
    }
    sleeps(host, &tab);
    tab
}

fn tile(host: &MockUiHost, window: &WindowId, name: &str) -> TabId {
    let chat = name == "unread-badge";
    let home = if chat {
        "https://chat.example/client/T1/C1".to_owned()
    } else {
        sheet("tile", name)
    };
    let tab = opened(host, window, name, &home);
    host.dispatch(Action::SetPin {
        tab: tab.clone(),
        pin: Some(TabPin::TILE),
    });
    shows(
        host,
        &tab,
        &home,
        if chat { PLAIN_ICON } else { SHEET_ICON },
    );
    let document = format!("https://docs.google.com/document/d/{name}/edit");
    match name {
        "document-open" => shows(host, &tab, &document, DOCUMENT_ICON),
        "unread-badge" => {
            let channel = "https://chat.example/client/T1/C2";
            shows(host, &tab, channel, UNREAD_ICON);
        }
        "asleep-same-icon" => {
            chromium_answers(host, &home, grid, SHEET_ICON);
            sleeps(host, &tab);
        }
        "back-on-the-sheet" => {
            shows(host, &tab, &document, DOCUMENT_ICON);
            host.dispatch(Action::ReturnToPinnedUrl { tab: tab.clone() });
        }
        "signed-out" => {
            shows(host, &tab, &document, DOCUMENT_ICON);
            let sign_in = "https://accounts.example/signin";
            shows(host, &tab, sign_in, SIGN_IN_ICON);
        }
        "asleep-wrong-guess" => {
            chromium_answers(host, &home, letterhead, DOCUMENT_ICON);
            sleeps(host, &tab);
        }
        _ => unreachable!("{name}"),
    }
    tab
}

pub(super) fn shoot_the_icons_of_several_apps_on_one_host() {
    for appearance in ["light", "dark"] {
        shoot(appearance);
    }
}

fn shoot(appearance: &str) {
    let mut tabs = Vec::new();
    let mut shot = Shot::open_unsettled(|host, window| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", appearance),
            from_sync: false,
        });
        let icons: [(&str, Paint); 5] = [
            (SHEET_ICON, grid),
            (DOCUMENT_ICON, letterhead),
            (PLAIN_ICON, plain),
            (UNREAD_ICON, badge),
            (SIGN_IN_ICON, door),
        ];
        for (icon, paint) in icons {
            host.set_favicon_image(icon, drawing(paint, 64));
        }
        for name in TILES {
            tabs.push(("tile", name, tile(host, window, name)));
        }
        for name in ROWS {
            tabs.push(("row", name, row(host, window, name)));
        }
    });
    let handle = shot.handle;
    shot.cx
        .simulate_window_resize(handle, gpui::size(gpui::px(900.), gpui::px(800.)));
    shot.cx.simulate_window_scale_factor_change(handle, 2.);
    for _ in 0..90 {
        shot.cx.advance_clock(FRAME);
        ardia_ui::sidebar::motion_clock::advance(FRAME);
        shot.redraw();
    }
    let places: Vec<_> = tabs
        .iter()
        .map(|(kind, name, tab)| {
            let icon = if *kind == "tile" {
                "tile-icon"
            } else {
                "tab-icon"
            };
            let at = drawn(&mut shot, &format!("{icon}:{}", tab.as_str()));
            (format!("{kind}-{name}"), at.expect("the icon is on screen"))
        })
        .collect();
    let sidebar = bounds_of(&mut shot, "sidebar");
    let (image, scale) = shot.capture();
    assert_eq!(scale, 2., "the window draws at its display scale");
    let save = |name: &str, at: gpui::Bounds<Pixels>| {
        let device = |points: Pixels| (f32::from(points) * scale).round() as u32;
        image::imageops::crop_imm(
            &image,
            device(at.left()),
            device(at.top()),
            device(at.size.width),
            device(at.size.height),
        )
        .to_image()
        .save(shots_dir().join(format!("{appearance}-{name}.png")))
        .expect("the png is written");
    };
    save("all", sidebar);
    for (name, at) in places {
        save(&name, at);
    }
}
