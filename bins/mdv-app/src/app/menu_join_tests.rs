//! Button menus use the toolkit's joined surface without moving the menu or its button's hit.

use super::tests::app;
use super::*;

fn pixel(a: &App, x: f32, y: f32) -> [u8; 4] {
    let (x, y) = (
        (x * a.scale).round() as usize,
        (y * a.scale).round() as usize,
    );
    let i = (y * a.screen.width as usize + x) * 4;
    a.screen.pixels[i..i + 4].try_into().unwrap()
}

/// With opaque menu colours we can distinguish the actual painted surface from the bar.
fn opaque(a: &mut App) {
    a.ui.popup.as_mut().unwrap().set_high_contrast(true);
    a.compose();
}

fn assert_tab(a: &App, hit: Hit, button: Rect) {
    let popup = a.ui.popup.as_ref().unwrap();
    let tab = popup.tab.expect("the menu is joined");
    assert_eq!(tab.hit, hit);
    assert_eq!(tab.button, button);
    assert_eq!(a.hit_rect(hit), Some(button), "the hit box is unchanged");
    let menu = popup.root().rect();
    assert_eq!(menu.y, button.bottom() + crate::ui::MENU_GAP);
    let [r, g, b] = a.pal.popup_line;
    assert_eq!(pixel(a, button.x, button.cy()), [r, g, b, 255]);
    let [r, g, b] = a.pal.popup;
    let fill = [r, g, b, 255];
    assert_eq!(pixel(a, button.x + 3.0, button.cy()), fill, "tab interior");
    for y in [button.bottom(), menu.y - 1.0, menu.y, menu.y + 1.0] {
        assert_eq!(pixel(a, button.cx(), y), fill, "continuous fill at y={y}");
    }
    assert_eq!(popup.glass_taken(), 0, "high contrast stays opaque");
}

#[test]
fn more_is_painted_as_one_tab_and_escape_restores_the_bar() {
    let mut a = app(&["showcase.md"]);
    let hit = Hit::Bar(BarItem::More);
    let button = a.hit_rect(hit).unwrap();
    let closed = a.screen.pixels.clone();
    a.activate(hit);
    opaque(&mut a);
    assert_tab(&a, hit, button);
    assert_eq!(
        a.ui.popup.as_ref().unwrap().root().rect().right(),
        button.right()
    );
    a.key_named(KeyName::Escape, None);
    a.compose();
    assert!(a.ui.popup.is_none());
    assert!(
        a.screen.pixels == closed,
        "closing restores the pixels under the tab and shadow"
    );
}

#[test]
fn recent_joins_its_button_and_its_submenu_does_not_replace_the_more_tab() {
    let mut a = app(&["showcase.md", "tables.md"]);
    let recent = Hit::Bar(BarItem::Recent);
    let button = a.hit_rect(recent).unwrap();
    a.activate(recent);
    opaque(&mut a);
    assert_tab(&a, recent, button);
    assert_eq!(
        a.ui.popup.as_ref().unwrap().tab.unwrap().label,
        Some("Recent")
    );

    a.ui.popup = None;
    let more = Hit::Bar(BarItem::More);
    let button = a.hit_rect(more).unwrap();
    a.activate(more);
    opaque(&mut a);
    a.open_popup(PopupKind::Recent);
    a.compose();
    assert!(a.ui.popup.as_ref().unwrap().submenu().is_some());
    assert_tab(&a, more, button);

    a.ui.popup = None;
    a.size = (330, 800);
    a.compose();
    assert!(a.hit_rect(recent).is_none());
    a.open_popup(PopupKind::Recent);
    a.compose();
    assert!(
        a.ui.popup.as_ref().unwrap().tab.is_none(),
        "Recent has no button here"
    );
}

#[test]
fn the_notes_sort_button_joins_the_sort_menu() {
    let mut a = app(&["showcase.md"]);
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/notes-library");
    a.ui.notes = crate::notes::Notes::new(Some(library));
    a.ui.notes.show(true);
    a.compose();
    let button = a.hit_rect(Hit::NotesSort).unwrap();
    a.activate(Hit::NotesSort);
    opaque(&mut a);
    assert_tab(&a, Hit::NotesSort, button);
    assert_eq!(
        a.ui.popup.as_ref().unwrap().root().rect().right(),
        button.right()
    );
}

#[test]
fn a_menu_pushed_up_or_off_its_button_is_drawn_separately() {
    let mut a = app(&["showcase.md"]);
    a.open_popup(PopupKind::Main);
    a.compose();
    assert!(a.ui.popup.as_ref().unwrap().tab.is_some());
    a.size = (1280, 320);
    a.compose();
    let popup = a.ui.popup.as_ref().unwrap();
    let button = a.hit_rect(Hit::Bar(BarItem::More)).unwrap();
    assert!(popup.root().rect().y < button.bottom());
    assert!(
        popup.tab.is_none(),
        "the short window pushes the menu above its anchor"
    );

    a.ui.popup = None;
    a.size = (1280, 800);
    a.compose();
    a.open_popup(PopupKind::Main);
    a.compose();
    a.size = (1500, 800);
    a.compose();
    let popup = a.ui.popup.as_ref().unwrap();
    let button = a.hit_rect(Hit::Bar(BarItem::More)).unwrap();
    assert!(popup.root().rect().right() < button.x);
    assert!(popup.tab.is_none(), "the button moved sideways on resize");
}

#[test]
fn the_frosted_root_uses_one_copy_for_its_tab_and_menu() {
    let mut a = app(&["showcase.md"]);
    a.open_popup(PopupKind::Main);
    a.compose();
    let popup = a.ui.popup.as_ref().unwrap();
    let button = popup.tab.expect("the frosted root joins its button").button;
    assert_eq!(popup.glass_taken(), 1);
    let [r, g, b] = a.pal.popup;
    assert_ne!(
        pixel(&a, button.cx(), button.bottom() - 2.0),
        [r, g, b, 255],
        "glass covers the tab too"
    );
    let menu = popup.root().rect();
    a.pointer_moved(menu.x + 40.0, menu.y + 18.0);
    a.compose();
    assert_eq!(a.ui.popup.as_ref().unwrap().glass_taken(), 1);
}

#[test]
fn the_button_face_stays_visible_on_the_first_frame_of_the_fade() {
    let mut a = app(&["showcase.md"]);
    let hit = Hit::Bar(BarItem::More);
    let b = a.hit_rect(hit).unwrap();
    let face = |a: &App| {
        (-7..8)
            .map(|x| pixel(a, b.cx() + x as f32, b.cy()))
            .collect::<Vec<_>>()
    };
    let closed = face(&a);
    assert!(
        closed.windows(2).any(|p| p[0] != p[1]),
        "the slice crosses the icon"
    );
    a.activate(hit);
    start_moving(&mut a);
    assert_eq!(a.menu_t.0, 0.0);
    assert_eq!(face(&a), closed);
}
