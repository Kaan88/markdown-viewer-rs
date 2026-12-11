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
