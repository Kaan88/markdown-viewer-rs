//! The scrollbars on the toolkit's `scroll::BarPointer`: a press on a track pages towards it at
//! once, again after 200 ms and then every 50 ms while the button is held, and stops once the
//! thumb reaches the pointer; a lost focus lets go.

use super::tests::app;
use super::*;

const MS: Duration = Duration::from_millis(1);

/// The page's track, and the point on it 60 % of the way down (below the thumb at the top).
fn page_track(a: &App) -> (Rect, (f32, f32)) {
    let track = a
        .hit_rect(Hit::ScrollBar(Scroller::Page))
        .expect("the page scrolls");
    (track, (track.cx(), track.y + track.h * 0.6))
}

fn page_thumb(a: &App) -> Rect {
    let (area, content, view, offset) = a.scroll_geom(Scroller::Page).unwrap();
    panes::scrollbar(area, content, view, offset).unwrap().1
}

#[test]
fn holding_the_track_pages_again_after_200_ms_and_stops_at_the_pointer() {
    let mut a = app(&["everything.md"]);
    let (_, (x, y)) = page_track(&a);
    let view = a.ws.viewport_height();
    a.pointer_moved(x, y);
    let t0 = Instant::now();
    a.left_press();
    let first = a.ws.scroll();
    assert!(
        (first - 0.9 * view).abs() <= 1.0,
        "one page of 90 % at once: {first} of {view}"
    );
    a.timers(t0 + 150 * MS);
    assert_eq!(a.ws.scroll(), first, "nothing more before 200 ms");
    a.timers(t0 + 260 * MS);
    let second = a.ws.scroll();
    assert!(second > first, "a second page after 200 ms");
    let mut t = t0 + 260 * MS;
    for _ in 0..400 {
        t += 50 * MS;
        a.timers(t);
    }
    let end = a.ws.scroll();
    assert!(end > second, "it went on paging");
    let thumb = page_thumb(&a);
    assert!(
        thumb.bottom() > y,
        "it stopped once the thumb reached the pointer: thumb {thumb:?}, pointer at {y}"
    );
    let max = a.ws.total_height() - a.ws.viewport_height();
    assert!(
        end < max,
        "before the end, where the pointer is: {end} of {max}"
    );
    a.left_release();
    assert!(a.ui.drag.is_none());
}

#[test]
fn losing_the_focus_stops_a_held_track() {
    let mut a = app(&["everything.md"]);
    let (_, (x, y)) = page_track(&a);
    a.pointer_moved(x, y);
    let t0 = Instant::now();
    a.left_press();
    let first = a.ws.scroll();
    assert!(first > 0.0);
    assert_eq!(a.ui.drag, Some(Drag::Bar(Scroller::Page)));
    a.end_held();
    assert!(a.ui.drag.is_none());
    a.timers(t0 + 400 * MS);
    a.timers(t0 + 1000 * MS);
    assert_eq!(a.ws.scroll(), first, "no page after the focus went");
    assert_eq!(a.bar_ptrs.get(Scroller::Page).deadline(), None);
    // The release that may come later does nothing either.
    a.left_release();
    assert_eq!(a.ws.scroll(), first);
}

/// The thumb, dragged, moves the page with it from where it was taken.
#[test]
fn a_dragged_thumb_moves_the_page_and_a_lost_focus_keeps_it_there() {
    let mut a = app(&["everything.md"]);
    let thumb = page_thumb(&a);
    a.pointer_moved(thumb.cx(), thumb.y + 4.0);
    a.left_press();
    assert_eq!(a.ws.scroll(), 0.0, "taking the thumb moves nothing");
    a.pointer_moved(thumb.cx(), thumb.y + 104.0);
    let dragged = a.ws.scroll();
    assert!(dragged > 0.0);
    a.end_held();
    a.pointer_moved(thumb.cx(), thumb.y + 304.0);
    assert_eq!(a.ws.scroll(), dragged, "the drag ended with the focus");
}

/// The same hold on the Outline pane's track: it pages at once, again after 200 ms, and stops
/// once the thumb reaches the pointer. It runs on its own pointer (`BarPointers`) and its own
/// place in the timer loop, so the page's test does not cover it.
#[test]
fn holding_the_outline_track_pages_again_after_200_ms_and_stops_at_the_pointer() {
    let mut a = app(&["everything.md"]);
    let side = Scroller::Pane(Side::Outline);
    let track = a
        .hit_rect(Hit::ScrollBar(side))
        .expect("the outline scrolls");
    let (x, y) = (track.cx(), track.y + track.h * 0.9);
    let view = a.ui.panes.outline_view;
    let max = a.ui.panes.outline_content - view;
    assert!(
        max > view,
        "the outline needs more than two pages for this test"
    );
    a.pointer_moved(x, y);
    let t0 = Instant::now();
    a.left_press();
    let first = a.ui.panes.outline_scroll;
    assert!(
        (first - 0.9 * view).abs() <= 1.0,
        "one page of 90 % at once: {first} of {view}"
    );
    a.timers(t0 + 150 * MS);
    assert_eq!(
        a.ui.panes.outline_scroll, first,
        "nothing more before 200 ms"
    );
    a.timers(t0 + 260 * MS);
    let second = a.ui.panes.outline_scroll;
    assert!(second > first, "a second page after 200 ms");
    let mut t = t0 + 260 * MS;
    for _ in 0..400 {
        t += 50 * MS;
        a.timers(t);
    }
    let end = a.ui.panes.outline_scroll;
    assert!(end >= second, "it never went back");
    let (_, bars) = a.bar_view(side).unwrap();
    let thumb = bars.0.expect("a bar").1;
    assert!(
        thumb.bottom() > y,
        "it stopped once the thumb reached the pointer: thumb {thumb:?}, pointer at {y}"
    );
    a.left_release();
    assert!(a.ui.drag.is_none());
}
