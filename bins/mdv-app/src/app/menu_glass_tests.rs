//! Frosted menus (toolkit #349): every menu of the window shows the page under it, blurred. The
//! blurred copy is taken once when a menu opens; it is taken again only when what is drawn
//! under the menu changed, and never under the system's contrast theme.

use super::tests::app;
use super::*;
use crate::ui::MenuBody;

/// The page's context menu, opened over the text of `showcase.md`.
fn page_menu(a: &mut App) {
    let page = a.areas.page;
    a.ui.mouse = (page.x + page.w * 0.3, page.y + 160.0);
    a.right_press();
    a.compose();
    assert_eq!(a.ui.popup_kind(), Some(PopupKind::Page));
}

fn taken(a: &App) -> u32 {
    a.ui.popup.as_ref().expect("a menu is open").glass_taken()
}

/// The menu takes one copy as it opens. Moving the pointer from row to row redraws the menu
/// (and the page under it, to clean it) but takes no new copy; the page drawn anew under the
/// menu (a picture arrived, the file changed) takes one.
#[test]
fn a_frosted_menu_blurs_the_page_once_and_again_only_when_the_page_changed() {
    let mut a = app(&["showcase.md"]);
    page_menu(&mut a);
    assert_eq!(taken(&a), 1, "one copy when the menu opens");
    let menu = a.ui.popup.as_ref().unwrap().root();
    let m = menu.rect();
    let rows: Vec<f32> = (0..menu.items.len())
        .filter(|&i| menu.items[i].enabled)
        .map(|i| m.y + overlays::menu_row_offset(&menu.items, i) + 16.0)
        .collect();
    assert!(rows.len() >= 2);
    let mut lit = Vec::new();
    for y in rows {
        a.pointer_moved(m.x + 40.0, y);
        a.compose();
        lit.push(a.ui.popup.as_ref().unwrap().root().hover);
    }
    lit.dedup();
    assert!(lit.len() >= 2 && lit.iter().all(Option::is_some), "{lit:?}");
    assert_eq!(taken(&a), 1, "the lit row moved: no new copy");
    a.page_again = true;
    a.compose();
    assert_eq!(taken(&a), 2, "the page under the menu was drawn anew");
    a.compose();
    assert_eq!(taken(&a), 2, "and nothing changed since");
}

/// Under the system's contrast theme the menus are the toolkit's opaque ones: no copy is taken.
#[test]
fn under_the_contrast_theme_a_menu_is_opaque() {
    let mut a = app(&["showcase.md"]);
    // A still run (a test, a shot) never asks the system: the menu opens on a moving one, and
    // is drawn at rest.
    a.still = false;
    a.contrast = Some(true);
    let page = a.areas.page;
    a.ui.mouse = (page.x + page.w * 0.3, page.y + 160.0);
    a.right_press();
    a.still = true;
    a.compose();
    assert_eq!(a.ui.popup_kind(), Some(PopupKind::Page));
    assert_eq!(taken(&a), 0, "an opaque menu takes no copy");
    a.ui.popup = None;
    a.compose();
    a.contrast = Some(false);
    page_menu(&mut a);
    assert_eq!(taken(&a), 1, "a frosted one does");
}

/// The main menu's submenu (Open recent) stands beside its parent, which the window draws
/// itself: when the parent's lit row changes, the submenu blurs what the parent now draws.
#[test]
fn a_submenu_takes_a_new_copy_when_its_parent_changed_under_it() {
    let mut a = app(&["showcase.md", "tables.md"]);
    a.open_popup(PopupKind::Main);
    a.compose();
    a.open_popup(PopupKind::Recent);
    a.compose();
    let sub = |a: &App| {
        a.ui.popup
            .as_ref()
            .unwrap()
            .submenu()
            .expect("Open recent is open")
            .glass_taken()
    };
    assert_eq!(sub(&a), 1);
    a.compose();
    assert_eq!(sub(&a), 1, "nothing changed");
    if let MenuBody::Cascade(c) = &mut a.ui.popup.as_mut().unwrap().body {
        c.menu_mut(0).unwrap().hover = Some(0);
    }
    a.overlay_sig = 0;
    a.compose();
    assert_eq!(sub(&a), 2, "the parent's lit row moved beside it");
}

#[test]
fn pointer_on_the_keyboard_row_redraws_it_and_refreshes_the_submenus_glass() {
    let mut a = app(&["showcase.md", "tables.md"]);
    a.open_popup(PopupKind::Main);
    a.compose();
    a.open_popup(PopupKind::Recent);
    a.compose();
    let popup = a.ui.popup.as_ref().unwrap();
    let i = popup.root().hover.unwrap();
    assert!(!popup.root().pointer_hover_fill_only());
    let row = popup.root().row_rect(i);
    let before = popup.submenu().unwrap().glass_taken();
    assert!(a.compose().0.is_empty());

    a.pointer_moved(row.x + 24.0, row.cy());
    assert!(
        !a.compose().0.is_empty(),
        "the same row uses a different highlight"
    );
    let popup = a.ui.popup.as_ref().unwrap();
    assert_eq!(popup.root().hover, Some(i));
    assert!(popup.root().pointer_hover_fill_only());
    assert_eq!(popup.submenu().unwrap().glass_taken(), before + 1);
}

/// The frame that opens a menu, frosted and opaque, at scale 1 and 1.5 (the figures in
/// `docs/HANDOFF.md`): `cargo test --release -p mdview --bin mdview menu_opening_frame_cost --
/// --ignored --nocapture`. Each figure is the median of 41 openings of the page menu and the
/// main menu over `showcase.md`, the whole frame composed (the page under the menu included).
#[test]
#[ignore]
fn menu_opening_frame_cost() {
    for scale in [1.0_f32, 1.5] {
        for main in [false, true] {
            for frosted in [false, true] {
                let mut a = app(&["showcase.md"]);
                a.scale = scale;
                a.size = (
                    (1280.0 * scale).round() as u32,
                    (800.0 * scale).round() as u32,
                );
                a.compose();
                let mut open = Vec::new();
                let mut later = Vec::new();
                for _ in 0..41 {
                    a.ui.popup = None;
                    a.compose();
                    if main {
                        a.open_popup(PopupKind::Main);
                    } else {
                        let page = a.areas.page;
                        a.ui.mouse = (page.x + page.w * 0.3, page.y + 160.0);
                        a.right_press();
                    }
                    if !frosted {
                        a.ui.popup.as_mut().unwrap().set_high_contrast(true);
                    }
                    let t = Instant::now();
                    a.compose();
                    open.push(t.elapsed().as_secs_f64() * 1000.0);
                    // A frame on which only the lit row moved.
                    let m = a.ui.popup.as_ref().unwrap().root().rect();
                    a.pointer_moved(m.x + 40.0, m.y + 20.0);
                    let t = Instant::now();
                    a.compose();
                    later.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                let median = |v: &mut Vec<f64>| {
                    v.sort_by(|x, y| x.total_cmp(y));
                    v[v.len() / 2]
                };
                println!(
                    "scale {scale} {} {}: opening frame {:.2} ms, lit row moved {:.2} ms",
                    if main { "main menu" } else { "page menu" },
                    if frosted { "frosted" } else { "opaque " },
                    median(&mut open),
                    median(&mut later)
                );
            }
        }
    }
}
