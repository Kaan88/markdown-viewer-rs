//! The toasts on the toolkit's `overlay::Toast`: a toast of text alone stands and draws where the
//! plain `Bubble::toast` did.

use super::tests::app;
use super::*;

/// The room under a toast (`TOAST_BOTTOM`, private in the toolkit) is the toolkit's: a plain
/// toast is placed where `Bubble::toast` places one, lifted by whole device pixels as before.
#[test]
fn a_plain_toast_stands_where_the_bubble_stood() {
    let mut a = app(&["showcase.md"]);
    for scale in [1.0_f32, 1.25, 1.5] {
        a.scale = scale;
        let page = a.areas.page;
        let mut p = Painter::new(&mut a.screen, &mut a.gfx, scale);
        for text in ["Copied", "Exported to a file with a rather long name.html"] {
            let note = Note {
                toast: Toast::new(text),
                action: None,
                plain: true,
            };
            for lift in [0.0, 13.3, 40.0, 80.0] {
                let mut b = Bubble::toast(&mut p, text, page);
                b.rect.y = toast_y(b.rect.y, lift, scale);
                let r = note.place(&mut p, page, lift, scale);
                assert_eq!(r.rect, b.rect, "{text} at {scale}, lift {lift}");
                assert_eq!(r.presence_bounds(), b.presence_bounds());
            }
        }
    }
}

/// A copy is confirmed with a tick before its words: the code block's Copy, which a test runs
/// without the system's clipboard.
#[test]
fn a_copy_is_confirmed_with_a_tick() {
    let mut a = app(&["showcase.md"]);
    a.ws.scroll_to(300.0);
    a.compose();
    crate::codebtn::COPIED.with(|c| c.borrow_mut().take());
    a.command(mdview::commands::CommandId::CopyCodeBlock);
    let s = a.ws.status_line().expect("a confirmation").clone();
    assert_eq!(s.text, "Code copied");
    assert_eq!(s.glyph, Some(mdshared_ui::glyph::CHECK));
    assert!(s.stack, "it stacks under the others, as a confirmation");
    a.compose();
    let (_, note, ..) = &a.toast_frame[0];
    assert!(!note.plain && note.action.is_none());
}

/// A print that could not open the browser says so with the warning sign, as a toast that
/// stands alone (release review 5). Undone (`set_status`), the toast has no glyph and is plain.
#[test]
fn a_print_failure_has_a_warning_sign() {
    let mut a = app(&["showcase.md"]);
    a.exporting = true;
    a.export_progress(export::Progress::Failed(export::FAILED_PRINT));
    assert!(!a.exporting);
    let s = a.ws.status_line().expect("the failure is said").clone();
    assert_eq!(s.text, "Could not open the browser to print");
    assert_eq!(s.glyph, Some(mdshared_ui::glyph::WARN));
    assert!(!s.stack && s.action.is_none());
    a.compose();
    let (_, note, ..) = &a.toast_frame[0];
    assert!(!note.plain, "drawn with its sign");
}

/// A refusal says so with a warning sign, in the place of the toasts showing.
#[test]
fn a_refusal_has_a_warning_sign() {
    let mut a = app(&["showcase.md"]);
    a.ws.warn("Could not open https://example.com/");
    let s = a.ws.status_line().unwrap();
    assert_eq!(s.glyph, Some(mdshared_ui::glyph::WARN));
    assert!(!s.stack && s.action.is_none());
}

/// After an export the toast has "Show in folder": the pointer on it underlines it, a press
/// shows the file in the file manager and the toast goes.
#[test]
fn an_export_toast_shows_the_file_in_its_folder() {
    let mut a = app(&["showcase.md"]);
    let file = std::env::temp_dir().join("mdview-toast-export.html");
    a.export_progress(super::export::Progress::Saved(file.clone()));
    a.compose();
    let s = a.ws.status_line().unwrap();
    assert_eq!(s.text, "Exported to mdview-toast-export.html");
    assert_eq!(s.action, Some(NoteAction::ShowInFolder(file.clone())));
    let (_, placed, _) = a.toast_placed[0].clone();
    let link = placed.action.expect("the toast has its link");
    a.pointer_moved(link.cx(), link.cy());
    assert!(matches!(a.toast_hover, Some((_, ToastHit::Action))));
    assert_eq!(
        a.hit_at(link.cx(), link.cy()),
        Some(Hit::Page),
        "under it is the page"
    );
    assert!(
        a.ui.hover.is_none(),
        "the page under the toast is not hovered"
    );
    a.compose();
    a.left_press();
    a.left_release();
    assert_eq!(a.revealed, [file]);
    assert!(a.ui.drag.is_none(), "the press did not reach the page");
    assert_eq!(a.toasts.current().count(), 0, "the toast goes");
}

/// When the file manager cannot show the exported file, the toast goes and a warning says so.
#[test]
fn a_failed_reveal_says_so() {
    let mut a = app(&["showcase.md"]);
    a.reveal_fails = true;
    let file = std::env::temp_dir().join("mdview-gone.html");
    a.reveal(&file);
    assert_eq!(a.revealed, [file]);
    let s = a.ws.status_line().expect("a warning");
    assert_eq!(s.text, "Could not show mdview-gone.html in its folder");
    assert_eq!(s.glyph, Some(mdshared_ui::glyph::WARN));
}

/// A toast of text alone takes no press: the page under it gets it, as before.
#[test]
fn a_plain_toast_lets_the_press_through_to_the_page() {
    let mut a = app(&["showcase.md"]);
    a.ws.confirm("Copied");
    a.compose();
    let r = a.toast_placed[0].1.rect;
    a.pointer_moved(r.cx(), r.cy());
    assert_eq!(a.toast_hover, None);
    a.left_press();
    assert_eq!(a.ui.drag, Some(Drag::Select), "the page took the press");
    a.left_release();
    assert_eq!(a.toasts.current().count(), 1, "the toast stays");
}
