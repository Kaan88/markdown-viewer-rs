//! Headless tests of the frosted chrome: which pixels of a composed frame carry the mark that
//! lets the backdrop through. There is no window, so the system is a stand-in that says yes.

use super::tests::app;
use super::*;
use crate::frost::frosted;
use crate::ui::PopupKind;
use mdshared_app::backdrop::Backdrop;
use mdshared_ui::frost::{MARK, System};

struct Yes;

impl System for Yes {
    fn available(&mut self) -> bool {
        true
    }
    fn set(&mut self, _: Backdrop) -> bool {
        true
    }
}

/// An app whose chrome is frosted, as after `sync_frost` in a focused window on Windows 11.
fn frosted_app() -> App {
    let mut app = app(&["showcase.md"]);
    app.ws.set_backdrop(Backdrop::Mica);
    app.focused = true;
    let pal = app.pal;
    assert!(app.frost.sync(Backdrop::Mica, true, &pal, &mut Yes));
    app.full = true;
    app
}

/// The alpha byte at device pixel (x, y).
fn alpha(app: &App, x: usize, y: usize) -> u8 {
    app.screen.pixels[(y * app.screen.width as usize + x) * 4 + 3]
}

/// Whether device pixel (x, y) lies in a frosted region of the last frame.
fn in_chrome(app: &App, x: usize, y: usize) -> bool {
    app.frost
        .areas
        .iter()
        .any(|a| x >= a.0 && x < a.2 && y >= a.1 && y < a.3)
}

/// (marked pixels outside the chrome, unmarked pixels inside it, pixels that are neither 255 nor
/// the mark).
fn census(app: &App) -> (usize, usize, usize) {
    let (w, h) = (app.screen.width as usize, app.screen.height as usize);
    let (mut stray, mut opaque_chrome, mut other) = (0, 0, 0);
    for y in 0..h {
        for x in 0..w {
            match (alpha(app, x, y), in_chrome(app, x, y)) {
                (MARK, false) => stray += 1,
                (255, true) => opaque_chrome += 1,
                (MARK, true) | (255, false) => {}
                _ => other += 1,
            }
        }
    }
    (stray, opaque_chrome, other)
}

#[test]
fn the_chrome_is_marked_and_the_page_is_not() {
    for scale in [1.0, 1.5] {
        let mut app = frosted_app();
        app.scale = scale;
        app.compose();
        let frosted_regions = REGIONS
            .iter()
            .filter(|r| frosted(**r) && app.areas.region(**r).is_some())
            .count();
        assert_eq!(app.frost.areas.len(), frosted_regions);
        assert_eq!(frosted_regions, 4, "title, bar, files pane, outline pane");
        assert_eq!(census(&app), (0, 0, 0), "scale {scale}");
        // The page's own pixels are opaque.
        let t = app.areas.page;
        let (x, y) = ((t.cx() * scale) as usize, (t.cy() * scale) as usize);
        assert_eq!(alpha(&app, x, y), 255);
        // A frame in which only the page is repainted (a scroll) leaves the marks as they are.
        app.ws.scroll_by(120.0);
        app.compose();
        assert_eq!(census(&app), (0, 0, 0));
    }
}

#[test]
fn a_theme_flip_draws_the_new_frosted_chrome_at_once() {
    let mut app = frosted_app();
    app.still = false;
    app.forced_motion = true;
    app.compose();
    assert_eq!(census(&app), (0, 0, 0));
    let old_key = mdshared_ui::frost::key_colour(&app.pal);

    app.ws.set_theme_choice(ThemeChoice::Light);
    app.sync_theme();
    assert_ne!(mdshared_ui::frost::key_colour(&app.pal), old_key);
    assert!(app.theme_fade.is_none(), "no snapshot of the old key");
    assert_eq!(app.theme_serial, 0);
    app.frost.sync(Backdrop::Mica, true, &app.pal, &mut Yes);
    app.compose();
    assert_eq!(census(&app), (0, 0, 0));
    assert!(app.anim_due.is_none());
    let first = app.screen.pixels.clone();
    app.full = true;
    app.compose();
    assert!(
        app.screen.pixels == first,
        "new key and palette on frame one"
    );
}

#[test]
fn enabling_frost_mid_theme_fade_releases_the_snapshot() {
    let mut app = app(&["showcase.md"]);
    app.still = false;
    app.forced_motion = true;
    app.compose();
    app.ws.set_theme_choice(ThemeChoice::Light);
    app.compose();
    assert!(app.theme_fade.is_some());

    // Apply the backdrop with the headless compositor stand-in.
    app.focused = true;
    app.ws.set_backdrop(Backdrop::Mica);
    assert!(app.frost.sync(Backdrop::Mica, true, &app.pal, &mut Yes));
    app.compose();
    assert!(app.theme_fade.is_none());
    assert!(app.anim_due.is_none());
    assert_eq!(census(&app), (0, 0, 0));
}

#[test]
fn a_menu_over_the_chrome_is_opaque_and_its_shadow_is_not() {
    let mut app = frosted_app();
    app.compose();
    app.open_popup(PopupKind::Main);
    app.compose();
    let menu = app
        .ui
        .popup
        .as_ref()
        .expect("the menu is open")
        .root()
        .rect();
    let button = app.hit_rect(Hit::Bar(BarItem::More)).unwrap();
    let tab = Rect::new(button.x, button.y, button.w, menu.y - button.y);
    // The tab's sides curve into the menu's top line.
    let f = mdshared_ui::menu::FILLET;
    let join = Rect::new(tab.x - f, menu.y - f, tab.w + 2.0 * f, f);
    let scale = app.scale;
    let (stray, opaque_chrome, other) = census(&app);
    assert_eq!((stray, other), (0, 0));
    assert!(opaque_chrome > 0, "the menu covers part of the chrome");
    // Every opaque chrome pixel belongs to the menu, its tab or the curve between them. The
    // middle of both surfaces is opaque wherever it lies over the chrome.
    let (w, h) = (app.screen.width as usize, app.screen.height as usize);
    let mut inside_marked = 0;
    for y in 0..h {
        for x in 0..w {
            if !in_chrome(&app, x, y) {
                continue;
            }
            let (lx, ly) = ((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
            if alpha(&app, x, y) == 255 {
                assert!(
                    menu.contains(lx, ly) || tab.contains(lx, ly) || join.contains(lx, ly),
                    "opaque chrome at {x},{y}"
                );
            } else if menu.inset(6.0).contains(lx, ly) || tab.inset(8.0).contains(lx, ly) {
                inside_marked += 1;
            }
        }
    }
    assert_eq!(inside_marked, 0);
    // The shadow just outside the menu, where it falls on the chrome, keeps the mark.
    let (sx, sy) = (
        ((menu.x - 3.0) * scale) as usize,
        (menu.cy() * scale) as usize,
    );
    if in_chrome(&app, sx, sy) {
        assert_eq!(alpha(&app, sx, sy), MARK);
    }
    let (sx, sy) = (
        ((tab.x - 3.0) * scale) as usize,
        (tab.cy() * scale) as usize,
    );
    assert!(in_chrome(&app, sx, sy));
    assert_eq!(
        alpha(&app, sx, sy),
        MARK,
        "the tab's shadow keeps the mark too"
    );
    // Closed again: the chrome under it is marked again.
    app.ui.popup = None;
    app.compose();
    assert_eq!(census(&app), (0, 0, 0));
}

#[test]
fn a_dialog_dims_the_chrome_without_making_it_opaque() {
    let mut app = frosted_app();
    app.compose();
    app.open_settings();
    app.compose();
    let (stray, _, other) = census(&app);
    assert_eq!((stray, other), (0, 0));
    // The title row's left end is outside the card: dimmed, still marked.
    assert_eq!(alpha(&app, 4, 4), MARK);
    // Closed again: nothing of the card is left on the chrome.
    app.close_settings();
    app.compose();
    assert_eq!(census(&app), (0, 0, 0));
}

#[test]
fn without_the_keyboard_or_the_setting_every_pixel_is_opaque() {
    let all_opaque = |app: &App| {
        app.screen
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[3] == 255)
    };
    // Focus lost: what `sync_frost` does when the look changes, then a frame.
    let mut app = frosted_app();
    app.compose();
    assert!(!all_opaque(&app));
    let pal = app.pal;
    assert!(app.frost.sync(Backdrop::Mica, false, &pal, &mut Yes));
    for px in app.screen.pixels.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    app.full = true;
    app.compose();
    assert!(all_opaque(&app));
    assert!(app.frost.areas.is_empty());
    // The setting off from the start: nothing is ever marked.
    let mut app = super::tests::app(&["showcase.md"]);
    app.focused = true;
    app.compose();
    assert!(all_opaque(&app));
    assert!(app.frost.key().is_none());
}

#[test]
fn the_setting_row_is_under_the_theme_and_choosing_keeps_it() {
    let mut app = super::tests::app(&["showcase.md"]);
    let rows = crate::settings::rows_of(&crate::settings::pages(&app.ws, false, false));
    let at = |id| rows.iter().position(|r| r.id() == Some(id));
    if cfg!(windows) {
        assert_eq!(
            at(crate::settings::BACKDROP),
            at(crate::settings::THEME).map(|i| i + 1)
        );
    } else {
        assert_eq!(at(crate::settings::BACKDROP), None);
    }
    assert_eq!(app.ws.backdrop(), Backdrop::Off);
    app.ws.set_backdrop(Backdrop::Acrylic);
    assert_eq!(app.ws.backdrop(), Backdrop::Acrylic);
}
