//! Pointer, wheel and keyboard input: turning winit events into hover, drags, clicks and keys.

use super::*;
use crate::textfield::FieldHit;
use mdshared_ui::scroll::Bars;
use mdshared_ui::viewport::Viewport;

impl App {
    // ---- pointer -------------------------------------------------------------------------------

    /// The whole window, logical px: where the diagram zoom view draws.
    pub(super) fn zoom_area(&self) -> Rect {
        let (w, h) = self.logical();
        Rect::new(0.0, 0.0, w, h)
    }

    /// A trackpad pinch (winit reports it on macOS), `ended` when the fingers are lifted. Over
    /// the diagram view it zooms the diagram about the pointer, by as much as the fingers moved;
    /// otherwise the page, in steps (audit 4, E9: it zoomed the page under the view).
    pub(super) fn pinch(&mut self, delta: f64, ended: bool) {
        if self.ui.zoom.is_some() {
            let area = self.zoom_area();
            let focus = self.ui.mouse;
            if let Some(view) = self.ui.zoom.as_mut()
                && delta.is_finite()
                && delta > -0.5
            {
                view.zoom_to(area, view.zoom * (1.0 + delta as f32), focus);
            }
            self.pinch.end();
            self.redraw();
            return;
        }
        let steps = self.pinch.add(delta);
        for _ in 0..steps.unsigned_abs() {
            self.command(if steps > 0 { C::ZoomIn } else { C::ZoomOut });
        }
        if ended {
            self.pinch.end();
        }
    }

    /// The trackpad's smart-zoom tap (two fingers, twice): the page's actual size, or over the
    /// diagram view the diagram's reading size.
    pub(super) fn double_tap(&mut self) {
        if self.ui.zoom.is_some() {
            let area = self.zoom_area();
            if let Some(view) = self.ui.zoom.as_mut() {
                view.zoom_to(area, 1.0, (area.cx(), area.cy()));
            }
            self.redraw();
            return;
        }
        self.command(C::ZoomReset);
    }

    pub(super) fn pointer_moved(&mut self, x: f32, y: f32) {
        self.pointer_moved_at(x, y, Instant::now());
    }

    /// [`pointer_moved`](Self::pointer_moved) with the time given, so a test counts the
    /// tooltip's rest from a clock of its own instead of sleeping.
    pub(super) fn pointer_moved_at(&mut self, x: f32, y: f32, now: Instant) {
        if self.presenting() {
            self.present_pointer(x, y);
            return;
        }
        self.ui.mouse = (x, y);
        if self.ui.zoom.is_some() {
            let hover = self.hit_at(x, y);
            if hover != self.ui.hover {
                self.ui.hover = hover;
            }
            if let Some(Drag::Zoom { last }) = self.ui.drag {
                let area = self.zoom_area();
                if let Some(view) = self.ui.zoom.as_mut() {
                    view.pan_by(area, x - last.0, y - last.1);
                }
                self.ui.drag = Some(Drag::Zoom { last: (x, y) });
            }
            self.set_cursor(match (self.ui.drag, hover) {
                (Some(_), _) => CursorIcon::Grabbing,
                (None, Some(Hit::ZoomClose)) => CursorIcon::Pointer,
                _ => CursorIcon::Grab,
            });
            self.redraw();
            return;
        }
        if self.ui.modal() {
            self.modal_pointer(x, y);
            return;
        }
        // A held row of the Notes face (the Manual sort): the drag follows the pointer.
        if self.ui.notes_drag.is_pressed() {
            let step = self.ui.notes_drag.move_to(x, y);
            if step != mdshared_ui::dnd::Step::Nothing {
                self.notes_drag_to(x, y);
                if step == mdshared_ui::dnd::Step::Started {
                    // The row is held, not pressed: the ghost takes the fill's place.
                    self.ui.pressed = None;
                }
            }
            self.redraw();
            return;
        }
        if let Some(drag) = self.ui.drag {
            self.drag_to(drag, x, y);
            self.redraw();
            return;
        }
        let edge = self.edge_at(x, y);
        let in_menu = self.ui.popup.as_ref().is_some_and(|p| p.contains(x, y));
        if let Some(p) = self.ui.popup.as_mut()
            && p.pointer(x, y, now)
        {
            self.wants_frame = true;
        }
        // A toast with a link takes the pointer over it; one of text alone lets it through.
        let toast = if edge.is_some() || in_menu {
            None
        } else {
            self.toast_at(x, y)
        };
        if toast != self.toast_hover {
            self.toast_hover = toast;
            self.wants_frame = true;
        }
        let hit = if edge.is_some() || in_menu || toast.is_some() {
            None
        } else {
            self.hit_at(x, y)
        };
        if hit != self.ui.hover {
            self.ui.hover = hit;
        }
        // On every move: the tip's wait starts again while the pointer moves on its control.
        self.update_tip(hit, (x, y), now);
        if let Some(d) = self.ui.dialog.as_ref() {
            let row = overlays::dialog_row_at(d, x, y);
            if row != self.ui.dlg_hover_row {
                self.ui.dlg_hover_row = row;
            }
        }
        // Page hover: the link hint and the cursor.
        let mut link = None;
        let mut card = None;
        let mut cursor = CursorIcon::Default;
        if let Some(dir) = edge {
            cursor = CursorIcon::from(dir);
        } else {
            match hit {
                Some(Hit::Page) => {
                    let (_, px, py) = self.page_point(x, y);
                    let hover = self.ws.hover(px, py);
                    cursor = if hover.pointing {
                        CursorIcon::Pointer
                    } else if hover.text {
                        CursorIcon::Text
                    } else {
                        CursorIcon::Default
                    };
                    link = hover.link;
                    card = hover.preview;
                }
                Some(Hit::Find) => cursor = CursorIcon::Text,
                Some(Hit::Splitter(_)) => cursor = CursorIcon::ColResize,
                _ => {}
            }
        }
        if matches!(toast, Some((_, ToastHit::Action))) {
            cursor = CursorIcon::Pointer;
        }
        if link != self.ui.link_hint {
            self.ui.link_hint = link;
        }
        self.update_card(card);
        self.set_cursor(cursor);
        self.redraw();
    }

    /// Where the held row of the Notes face would land: a place between the pane's rows,
    /// while the pointer is over them, by the toolkit's arithmetic on a list of rows of one
    /// height (top half of a row before it, bottom half before the next).
    fn notes_drag_to(&mut self, x: f32, y: f32) {
        let Some(r) = self.areas.files else {
            return;
        };
        let area = Rect::new(
            r.x,
            r.y + mdshared_ui::pane::HEAD,
            r.w,
            (r.h - mdshared_ui::pane::HEAD).max(0.0),
        );
        let rows = mdshared_ui::rows::Rows {
            row_h: panes::ROW,
            view: area.h,
            count: self.ui.notes.rows.len(),
            scroll: self.ui.panes.files_scroll,
        };
        let place = mdshared_ui::dnd::place::in_rows(&rows, area, x, y, false).map(|s| s.place);
        let _ = self.ui.notes_drag.set_target(place);
    }

    /// The toast with a link under the point, and the part of it the point is on. Only a toast
    /// that is there (not leaving) and has a link takes the pointer: one of text alone lets
    /// presses and hover through to the page, as toasts always did.
    pub(super) fn toast_at(&self, x: f32, y: f32) -> Option<(u64, ToastHit)> {
        self.toast_placed.iter().find_map(|(key, placed, _)| {
            let acts = (self.toasts.current()).any(|(k, n)| k == *key && n.action.is_some());
            if !acts {
                return None;
            }
            placed.hit(x, y).map(|part| (*key, part))
        })
    }

    /// The link of toast `key` was clicked: the toast goes, and its action is done.
    pub(super) fn toast_act(&mut self, key: u64) {
        let Some(action) = (self.toasts.current())
            .find(|(k, _)| *k == key)
            .and_then(|(_, n)| n.action.clone())
        else {
            return;
        };
        self.toasts.hide(key);
        self.toast_hover = None;
        match action {
            NoteAction::ShowInFolder(path) => self.reveal(&path),
            NoteAction::Open(path) => {
                let _ = self.ws.open(&path);
            }
        }
    }

    /// Shows `path` in the system's file manager (a test records it instead). When it cannot be
    /// shown (the file was deleted or moved since), a warning says so.
    pub(super) fn reveal(&mut self, path: &Path) {
        #[cfg(test)]
        let shown = {
            self.revealed.push(path.to_path_buf());
            !self.reveal_fails
        };
        #[cfg(not(test))]
        let shown = platform::reveal_in_file_manager(path);
        if !shown {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            self.ws
                .warn(&format!("Could not show {name} in its folder"));
        }
    }

    /// The pointer is at `at` over `hit`: the tooltip waits for it to rest there (the owner's
    /// rule, "From resting"), shows at once beside one showing, and goes when it leaves.
    /// The tooltip under the pointer at `now`: its rest is counted from the pointer's last move,
    /// so a test gives it a clock of its own (`pointer_moved_at`).
    pub(super) fn update_tip(&mut self, hit: Option<Hit>, at: (f32, f32), now: Instant) {
        let over = hit.and_then(|h| {
            Some(mdshared_ui::tooltip::Over {
                key: h,
                text: chrome::tooltip(h, &self.ws, self.maximized)?,
                anchor: self.hit_rect(h).unwrap_or_default(),
            })
        });
        if self.ui.tips.hover_at(now, over, at) {
            self.wants_frame = true;
        }
    }

    pub(super) fn drag_to(&mut self, drag: Drag, x: f32, y: f32) {
        match drag {
            Drag::Tab {
                index,
                x: start,
                moving,
            } => {
                let moving = moving || (x - start).abs() > 5.0;
                let mut index = index;
                if moving {
                    let target =
                        self.hits[Region::Title.index()]
                            .iter()
                            .find_map(|(h, r)| match h {
                                Hit::Tab(j) if x >= r.x && x < r.right() => Some(*j),
                                _ => None,
                            });
                    if let Some(t) = target.filter(|&t| t != index)
                        && self.ws.move_tab(index, t)
                    {
                        index = t;
                    }
                }
                self.ui.drag = Some(Drag::Tab {
                    index,
                    x: start,
                    moving,
                });
            }
            Drag::Splitter {
                side,
                x: start,
                width,
            } => {
                let (w, _) = self.logical();
                let other = match side {
                    Side::Files => {
                        if self.ui.panes.outline {
                            self.ui.panes.outline_w
                        } else {
                            0.0
                        }
                    }
                    Side::Outline => {
                        if self.ui.panes.files {
                            self.ui.panes.files_w
                        } else {
                            0.0
                        }
                    }
                };
                let max = PANE_MAX.min(w - other - PAGE_MIN).max(PANE_MIN);
                let next = match side {
                    Side::Files => width + (x - start),
                    Side::Outline => width - (x - start),
                }
                .clamp(PANE_MIN, max)
                .round();
                match side {
                    Side::Files => self.ui.panes.files_w = next,
                    Side::Outline => self.ui.panes.outline_w = next,
                }
            }
            Drag::Bar(target) => {
                if let Some((mut vp, bars)) = self.bar_view(target) {
                    let out = self
                        .bar_ptrs
                        .get_mut(target)
                        .pointer_move(&mut vp, bars, x, y);
                    if out.scrolled {
                        self.set_scroll(target, vp.offset.1 as f32);
                    }
                }
            }
            Drag::Select => {
                if !self.ws.is_pressing() {
                    self.ui.drag = None;
                    self.ui.autoscroll_due = None;
                    return;
                }
                let (vr, px, py) = self.page_point(x, y);
                self.ws.pointer_drag(px, py);
                let outside = y < vr.y || y >= vr.bottom();
                if outside && self.ui.autoscroll_due.is_none() {
                    self.ui.autoscroll_due = Some(Instant::now() + AUTOSCROLL_TICK);
                } else if !outside {
                    self.ui.autoscroll_due = None;
                }
            }
            Drag::FindSelect => {
                if let Some(hit) = self.find_hit() {
                    let now = Instant::now();
                    let field = &mut self.ui.find;
                    if self
                        .find_pointer
                        .pointer_move(field, &mut self.gfx, hit, (x, y), now)
                    {
                        self.caret_reset();
                    }
                }
            }
            Drag::Zoom { last } => {
                let area = self.zoom_area();
                if let Some(view) = self.ui.zoom.as_mut() {
                    view.pan_by(area, x - last.0, y - last.1);
                }
                self.ui.drag = Some(Drag::Zoom { last: (x, y) });
            }
        }
    }

    /// Scroll geometry for a scroller: (view area, content, view, offset) in matching units.
    pub(super) fn scroll_geom(&self, target: Scroller) -> Option<(Rect, f32, f32, f32)> {
        match target {
            Scroller::Page => {
                let vr = page::viewport_bars(&self.ws, self.areas.page, self.bars);
                Some((
                    vr,
                    self.ws.total_height(),
                    self.ws.viewport_height(),
                    self.ws.scroll(),
                ))
            }
            Scroller::Pane(Side::Files) => {
                let r = self.areas.files?;
                let list = Rect::new(
                    r.x,
                    r.bottom() - self.ui.panes.files_view,
                    r.w,
                    self.ui.panes.files_view,
                );
                Some((
                    list,
                    self.ui.panes.files_content,
                    self.ui.panes.files_view,
                    self.ui.panes.files_scroll,
                ))
            }
            Scroller::Pane(Side::Outline) => {
                let r = self.areas.outline?;
                let list = Rect::new(
                    r.x,
                    r.bottom() - self.ui.panes.outline_view,
                    r.w,
                    self.ui.panes.outline_view,
                );
                Some((
                    list,
                    self.ui.panes.outline_content,
                    self.ui.panes.outline_view,
                    self.ui.panes.outline_scroll,
                ))
            }
            Scroller::Dialog => {
                let d = self.ui.dialog.as_ref()?;
                Some((d.list, d.content, d.view, d.scroll))
            }
        }
    }

    pub(super) fn set_scroll(&mut self, target: Scroller, offset: f32) {
        match target {
            Scroller::Page => {
                self.ws.scroll_to(offset);
            }
            Scroller::Pane(side) => {
                let cur = *self.ui.panes.scroll_mut(side);
                self.ui.panes.scroll_by(side, offset - cur);
            }
            Scroller::Dialog => {
                if let Some(d) = self.ui.dialog.as_mut() {
                    d.scroll = offset.clamp(0.0, (d.content - d.view).max(0.0)).round();
                }
            }
        }
    }

    /// `target`'s scroll as the toolkit's bar pointer takes it: the view (`f64`, down only) and
    /// the bar, as `scroll_geom` and the drawing make it.
    pub(super) fn bar_view(&self, target: Scroller) -> Option<(Viewport, Bars)> {
        let (area, content, view, offset) = self.scroll_geom(target)?;
        let bars = (panes::scrollbar(area, content, view, offset), None);
        let mut vp = Viewport::new((0.0, f64::from(content)), (0.0, f64::from(view)));
        vp.offset.1 = f64::from(offset);
        Some((vp, bars))
    }

    /// A held track's repeat is due at `now`: one more page, unless the thumb has reached the
    /// pointer or the end. A scroller that is gone lets go.
    pub(super) fn bar_tick(&mut self, target: Scroller, now: Instant) {
        let Some((mut vp, bars)) = self.bar_view(target) else {
            self.bar_ptrs.get_mut(target).cancel();
            return;
        };
        let out = self.bar_ptrs.get_mut(target).tick(&mut vp, bars, now);
        if out.scrolled {
            self.set_scroll(target, vp.offset.1 as f32);
            self.wants_frame = true;
        }
    }

    /// Counts this press with the last ones: 1, 2 or 3 for a single, double or triple click.
    fn click_count(&mut self, x: f32, y: f32) -> u32 {
        let now = Instant::now();
        let clicks = match self.ui.last_press {
            Some((t, (px, py), n))
                if now - t < platform::double_click_time()
                    && (px - x).abs() <= CLICK_SLOP
                    && (py - y).abs() <= CLICK_SLOP =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        self.ui.last_press = Some((now, (x, y), clicks));
        clicks
    }

    pub(super) fn left_press(&mut self) {
        self.notes_press_stamp = None;
        // Another press can be the second half of a double click or the start of a new action.
        self.picture_click = None;
        if self.presenting() {
            self.present_press();
            return;
        }
        if self.ui.zoom.is_some() {
            self.ui.tips.hide();
            self.ui.card = None;
            self.ui.link_hint = None;
            let (x, y) = self.ui.mouse;
            if self.hit_at(x, y) == Some(Hit::ZoomClose) {
                self.ui.pressed = Some(Hit::ZoomClose);
            } else {
                self.ui.drag = Some(Drag::Zoom { last: (x, y) });
            }
            self.set_cursor(CursorIcon::Grabbing);
            self.redraw();
            return;
        }
        let (x, y) = self.ui.mouse;
        self.ui.tips.press(self.ui.hover);
        self.ui.card = None;
        if let Some(dir) = self.edge_at(x, y) {
            if let Some(w) = &self.window {
                let _ = w.drag_resize_window(dir);
            }
            return;
        }
        if self.ui.modal() {
            let clicks = self.click_count(x, y);
            self.modal_press(clicks);
            return;
        }
        if let Some(p) = &self.ui.popup {
            if p.contains(x, y) {
                return;
            }
            self.ui.popup = None;
            self.redraw();
            return;
        }
        // A toast's link: the press is the toast's, and its link acts.
        if let Some((key, part)) = self.toast_at(x, y) {
            if part == ToastHit::Action {
                self.toast_act(key);
            }
            self.redraw();
            return;
        }
        let Some(hit) = self.hit_at(x, y) else { return };
        // Clicking elsewhere takes focus from the find box, except for its own buttons.
        if !matches!(
            hit,
            Hit::Find | Hit::FindClear | Hit::Bar(BarItem::FindNext | BarItem::FindPrev)
        ) {
            self.ui.find_focused = false;
        }
        // Likewise the Outline pane's rows: a click anywhere but on them gives the keyboard back.
        if !matches!(
            hit,
            Hit::OutlineRow(_)
                | Hit::BacklinkRow(_)
                | Hit::ScrollBar(Scroller::Pane(Side::Outline))
        ) {
            self.ui.outline_focus = None;
        }
        let clicks = self.click_count(x, y);
        // A press anywhere else ends the find box's run of clicks.
        if hit != Hit::Find {
            self.find_pointer.cancel();
        }
        self.redraw();
        match hit {
            Hit::Backdrop => self.close_dialog(),
            Hit::TitleDrag => {
                if clicks == 2 {
                    // On a Mac what its setting says (zoom, minimise or nothing).
                    match &self.window {
                        Some(w) if mdshared_ui::chrome::NATIVE_FRAME => {
                            mdshared_ui::window::title_double_click(w)
                        }
                        _ => self.toggle_maximized(),
                    }
                } else if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
            }
            Hit::Tab(i) => {
                self.ws.activate(i);
                self.ui.drag = Some(Drag::Tab {
                    index: i,
                    x,
                    moving: false,
                });
            }
            Hit::Splitter(side) => {
                let width = match side {
                    Side::Files => self.areas.files.map_or(self.ui.panes.files_w, |r| r.w),
                    Side::Outline => self.areas.outline.map_or(self.ui.panes.outline_w, |r| r.w),
                };
                self.ui.drag = Some(Drag::Splitter { side, x, width });
            }
            Hit::ScrollBar(target) => {
                // The thumb is held where it was taken; a press on the track pages towards the
                // press by 90 % of the view, as it always did, and again while it is held.
                let Some((mut vp, bars)) = self.bar_view(target) else {
                    return;
                };
                let overlap = 0.1 * vp.view.1;
                let bar = self.bar_ptrs.get_mut(target);
                *bar = bar.overlap(overlap);
                let out = bar.press(&mut vp, bars, x, y, Instant::now());
                if out.over {
                    self.ui.drag = Some(Drag::Bar(target));
                }
                if out.scrolled {
                    self.set_scroll(target, vp.offset.1 as f32);
                }
            }
            Hit::Page => {
                let (_, px, py) = self.page_point(x, y);
                self.ws.pointer_press(px, py, clicks);
                self.ui.drag = Some(Drag::Select);
            }
            Hit::Find => {
                self.ui.find_focused = true;
                let Some(hit) = self.find_hit() else {
                    return;
                };
                // The shared field's pointer counts the clicks (a word, then all of it) and
                // extends with Shift. A press in the box around the text, on the magnifier or
                // past the end, is taken at the nearest edge of the text, as before.
                let r = hit.area;
                let at = (
                    x.clamp(r.x, (r.right() - 0.5).max(r.x)),
                    y.clamp(r.y, (r.bottom() - 0.5).max(r.y)),
                );
                let field = &mut self.ui.find;
                if self
                    .find_pointer
                    .press(field, &mut self.gfx, hit, at, self.mods, Instant::now())
                {
                    self.ui.drag = Some(Drag::FindSelect);
                }
                self.caret_reset();
            }
            Hit::DlgCard => {}
            Hit::NotesRow(i) => {
                if self.notes_drawn_stamp != self.ui.notes.row_stamp {
                    return;
                }
                self.notes_press_stamp = Some(self.ui.notes.row_stamp);
                // The Manual sort allows a held row to become a drag.
                if self.ui.notes.can_drag(i)
                    && let Some(held) = self.ui.notes.held(i)
                    && let Some(r) = self.hit_rect(hit)
                {
                    self.ui.notes_drag.press(x, y, held, r);
                }
                self.ui.pressed = Some(hit);
            }
            h if h.is_button() => self.ui.pressed = Some(h),
            _ => {}
        }
    }

    pub(super) fn left_release(&mut self) {
        // An input event can arrive before the frame that applies the new palette.
        if self.pal.dark != (self.ws.theme().name == mdview_render::DARK.name) {
            self.end_held();
            self.ui.last_press = None;
            self.redraw();
            return;
        }
        if self
            .notes_press_stamp
            .take()
            .is_some_and(|stamp| stamp != self.ui.notes.row_stamp)
        {
            self.ui.pressed = None;
            self.ui.notes_drag.cancel();
            self.redraw();
            return;
        }
        let (x, y) = self.ui.mouse;
        self.ui.autoscroll_due = None;
        if self.presenting() {
            self.present_release();
            return;
        }
        if self.ui.zoom.is_some() {
            if self.ui.pressed.take() == Some(Hit::ZoomClose)
                && self.hit_at(x, y) == Some(Hit::ZoomClose)
            {
                self.close_zoom();
            }
            self.ui.drag = None;
            self.set_cursor(CursorIcon::Grab);
            self.redraw();
            return;
        }
        if self.ui.modal() {
            self.modal_release();
            return;
        }
        // A held row of the Notes face: a click folds or opens it, a drop moves it.
        if self.ui.notes_drag.is_pressed() {
            self.ui.pressed = None;
            match self.ui.notes_drag.release() {
                mdshared_ui::dnd::Release::Click(held) => self.notes_row(held.row()),
                mdshared_ui::dnd::Release::Drop { source, target } => {
                    self.notes_apply_drop(source, target);
                }
                _ => {}
            }
            self.redraw();
            return;
        }
        if let Some(drag) = self.ui.drag.take() {
            if matches!(drag, Drag::Splitter { .. }) {
                let panes = &self.ui.panes;
                self.ws
                    .set_pane_widths(panes.files_w as u32, panes.outline_w as u32);
            }
            if drag == Drag::Select {
                let (_, px, py) = self.page_point(x, y);
                let click = self.ws.pointer_release(px, py);
                self.handle_click(click);
            }
            if drag == Drag::FindSelect {
                self.find_pointer.release();
            }
            if let Drag::Bar(target) = drag {
                match self.bar_view(target) {
                    Some((_, bars)) => {
                        let _ = self.bar_ptrs.get_mut(target).release(bars, x, y);
                    }
                    None => {
                        self.bar_ptrs.get_mut(target).cancel();
                    }
                }
            }
            self.redraw();
            return;
        }
        if let Some(p) = self.ui.popup.as_mut()
            && p.contains(x, y)
        {
            if let mdshared_ui::submenu::Outcome::Chosen(act) = p.click(x, y) {
                self.choose(act, false);
            }
            self.redraw();
            return;
        }
        if let Some(pressed) = self.ui.pressed.take() {
            if self.hit_at(x, y) == Some(pressed) {
                self.activate(pressed);
            }
            self.redraw();
        }
    }

    /// The window lost the focus: whatever the left button held is let go, and nothing acts.
    /// winit sends no release when the window loses the mouse capture (on Windows, Alt+Tab or a
    /// dialog during a drag), so without this the next plain move after coming back still
    /// dragged. A pane keeps the width it was dragged to, as a release keeps it; a press on the
    /// page or a slide follows no link; a pressed button is not clicked.
    pub(super) fn end_held(&mut self) {
        self.picture_click = None;
        self.notes_press_stamp = None;
        self.ui.autoscroll_due = None;
        self.ui.pressed = None;
        self.ws.pointer_cancel();
        if let Some(show) = self.ui.present.as_mut() {
            show.cancel_press();
            show.overview_cancel();
        }
        // Every toolkit model that can hold a press, in one list (`press::let_go_all`), so one
        // added later is not left out: the find box's pointer, the scrollbars (a held track
        // stops paging, a dragged thumb stays where it was dragged to), the palette (a press
        // on it chooses nothing; a drag in its box ends with the selection kept) and the Notes
        // face's held row (it is put back where it was taken, and nothing moves).
        let mut palette = self.ui.palette.as_mut().map(|p| &mut p.palette);
        let palette_open = palette.is_some();
        let notes_drag = &mut self.ui.notes_drag;
        if mdshared_ui::press::let_go_all(&mut [
            &mut self.find_pointer,
            &mut self.bar_ptrs,
            &mut palette,
            notes_drag,
        ]) && palette_open
        {
            self.modal_changed();
        }
        // Settings' cancel stays beside the list: its answer must be acted on.
        if let Some(f) = self.ui.settings.as_mut() {
            let out = f.cancel();
            self.settings_outcome(out);
        }
        if let Some(Drag::Splitter { .. }) = self.ui.drag.take() {
            let panes = &self.ui.panes;
            self.ws
                .set_pane_widths(panes.files_w as u32, panes.outline_w as u32);
        }
    }

    /// Opens `popup` as the window's menu. Its menus are frosted unless the system's contrast
    /// theme is on, when they are the toolkit's opaque ones (asked once per opening; on Linux
    /// the answer is false without asking, `platform::system_high_contrast`).
    pub(super) fn show_popup(&mut self, mut popup: Popup) {
        self.picture_click = None;
        popup.set_high_contrast(self.high_contrast());
        self.ui.popup = Some(popup);
    }

    pub(super) fn right_press(&mut self) {
        // The list of slides: its box's edit menu.
        if let Some(show) = self.ui.present.as_mut()
            && show.overview_open()
        {
            let (x, y) = self.ui.mouse;
            let out = show.overview_right_press(x, y, &mut self.gfx);
            self.overview_done(out, Instant::now());
            return;
        }
        if self.presenting() || self.ui.zoom.is_some() {
            return;
        }
        let (x, y) = self.ui.mouse;
        self.ui.tips.hide();
        self.ui.card = None;
        if self.ui.palette.is_some() {
            self.palette_right_press();
            return;
        }
        if self.ui.dialog.is_some() || self.ui.modal() {
            return;
        }
        self.ui.popup = None;
        match self.hit_at(x, y) {
            Some(Hit::Tab(i) | Hit::TabClose(i)) => {
                self.show_popup(Popup::new(
                    PopupKind::Tab(i),
                    overlays::tab_menu(&self.ws, i, self.ui.notes.available, x, y + 2.0),
                ));
            }
            Some(Hit::Page) => {
                let (_, px, py) = self.page_point(x, y);
                let ctx = self.ws.context_at(px, py);
                // A page of a saved file, with a notes library to add it to.
                let library = self.ui.notes.available
                    && self
                        .ws
                        .active_tab()
                        .is_some_and(|t| !t.is_untitled() && !t.is_missing());
                self.show_popup(Popup::new(
                    PopupKind::Page,
                    overlays::page_menu(&ctx, library, x + 2.0, y + 2.0),
                ));
            }
            Some(Hit::Find | Hit::FindClear) => {
                // The box takes the focus and keeps its selection, so Cut and Copy act on it.
                self.find_pointer.cancel();
                self.ui.find_focused = true;
                self.caret_reset();
                let find = &self.ui.find;
                self.show_popup(Popup::new(
                    PopupKind::Find,
                    overlays::find_menu(!find.is_empty(), find.has_selection(), x + 2.0, y + 2.0),
                ));
            }
            _ => {}
        }
        self.redraw();
    }

    /// The mouse's Back and Forward buttons, and Alt+Left and Alt+Right.
    pub(super) fn travel(&mut self, back: bool) {
        self.picture_click = None;
        if self.presenting()
            || self.ui.zoom.is_some()
            || self.ui.dialog.is_some()
            || self.ui.modal()
        {
            return;
        }
        self.ui.popup = None;
        self.ui.tips.hide();
        self.ui.card = None;
        if back {
            self.ws.go_back();
        } else {
            self.ws.go_forward();
        }
        self.redraw();
    }

    pub(super) fn middle_press(&mut self) {
        if self.presenting() || self.ui.zoom.is_some() {
            return;
        }
        let (x, y) = self.ui.mouse;
        if self.ui.dialog.is_some() || self.ui.popup.is_some() || self.ui.modal() {
            return;
        }
        if let Some(Hit::Tab(i) | Hit::TabClose(i)) = self.hit_at(x, y) {
            self.picture_click = None;
            self.ws.close(i);
            self.redraw();
        }
    }

    pub(super) fn wheel(&mut self, delta: MouseScrollDelta) {
        self.picture_click = None;
        let (x, y) = self.ui.mouse;
        self.ui.card = None;
        // Notches (positive = towards the user = scroll up) and device px.
        let (notches, pixels) = match delta {
            MouseScrollDelta::LineDelta(_, dy) => (dy, None),
            MouseScrollDelta::PixelDelta(p) => (p.y as f32 / (48.0 * self.scale), Some(p.y as f32)),
        };
        if self.presenting() {
            self.present_wheel(notches, pixels);
            return;
        }
        if self.ui.zoom.is_some() {
            let area = self.zoom_area();
            if let Some(view) = self.ui.zoom.as_mut() {
                view.zoom_by(area, notches, (x, y));
            }
            self.redraw();
            return;
        }
        if self.ui.modal() {
            let dy = match pixels {
                Some(py) => -py / self.scale,
                None => -notches * PANE_WHEEL,
            };
            self.modal_wheel(dy);
            return;
        }
        if let Some(p) = self.ui.popup.as_mut() {
            // While a menu is open the wheel belongs to the menus: over one taller than its room it
            // scrolls it; over one that fits, or outside all of them, it does nothing (a click
            // outside closes the menus, the wheel does not).
            let dy = match pixels {
                Some(py) => -py / self.scale,
                None => -notches * PANE_WHEEL,
            };
            if p.wheel(x, y, dy) {
                self.redraw();
            }
            return;
        }
        if self.ui.dialog.is_some() {
            if let Some(d) = self.ui.dialog.as_ref() {
                let next = d.scroll - notches * PANE_WHEEL;
                self.set_scroll(Scroller::Dialog, next);
            }
            self.redraw();
            return;
        }
        if self.mods.ctrl {
            self.wheel_rest += notches;
            while self.wheel_rest >= 1.0 {
                self.wheel_rest -= 1.0;
                self.ws.zoom_in();
            }
            while self.wheel_rest <= -1.0 {
                self.wheel_rest += 1.0;
                self.ws.zoom_out();
            }
            self.redraw();
            return;
        }
        let over = |r: Option<Rect>| r.is_some_and(|r| r.contains(x, y));
        if over(self.areas.files) {
            self.ui.panes.scroll_by(Side::Files, -notches * PANE_WHEEL);
        } else if over(self.areas.outline) {
            self.ui
                .panes
                .scroll_by(Side::Outline, -notches * PANE_WHEEL);
        } else {
            match pixels {
                Some(py) => self.ws.scroll_by(-py),
                None => self.ws.scroll_lines(-notches * WHEEL_LINES),
            };
            if self.ws.is_pressing() {
                // Keep extending a selection while the wheel moves the page under the pointer.
                self.drag_to(Drag::Select, x, y);
            }
            // The page moved under the pointer: refresh the link hint and cursor.
            self.pointer_moved(x, y);
        }
        self.redraw();
    }

    pub(super) fn handle_click(&mut self, click: Click) {
        match click {
            Click::Link(outcome) => self.link_outcome(outcome),
            Click::Task(crate::workspace::TaskClick::Ask) => {
                self.open_dialog(DialogKind::AllowEdit);
            }
            Click::Diagram(source) => self.open_zoom(source),
            Click::Picture(image) => {
                if let Some(origin) = self.zoom_origin() {
                    let pressed = self.ui.last_press.map_or_else(Instant::now, |(t, ..)| t);
                    self.picture_click =
                        Some((image, pressed + platform::double_click_time(), origin));
                }
            }
            _ => {}
        }
    }

    pub(super) fn link_outcome(&mut self, outcome: LinkOutcome) {
        if let LinkOutcome::OpenUrl(url) = outcome
            && !platform::open_url(&url)
        {
            self.ws.warn(&format!("Could not open {url}"));
        }
    }

    pub(super) fn toggle_maximized(&mut self) {
        if let Some(w) = &self.window {
            w.set_maximized(!w.is_maximized());
        }
    }

    // ---- keyboard ------------------------------------------------------------------------------

    /// Where the find box's text is drawn, as `chrome::draw_find` draws it: for its pointer.
    pub(super) fn find_hit(&self) -> Option<FieldHit> {
        let frame = self.hit_rect(Hit::Find)?;
        let (area, _) = chrome::find_parts(frame, !self.ui.find.is_empty());
        Some(FieldHit {
            area,
            face: Face::Ui,
            size: 13.0,
            scale: self.scale,
        })
    }

    /// The find box's selection is held past one of its ends: its text scrolls on while the
    /// pointer rests there. With the box gone the drag ends, so the timer stops.
    pub(super) fn find_tick(&mut self, now: Instant) {
        let Some(hit) = self.find_hit() else {
            self.find_pointer.release();
            return;
        };
        let field = &mut self.ui.find;
        if self.find_pointer.tick(field, &mut self.gfx, hit, now) {
            self.caret_reset();
            self.wants_frame = true;
        }
    }

    pub(super) fn caret_reset(&mut self) {
        self.ui.caret_on = true;
        self.ui.caret_due = platform::caret_blink_time().map(|d| Instant::now() + d);
    }

    pub(super) fn find_changed(&mut self) {
        let q = self.ui.find.text().to_string();
        self.ws.find_set(&q);
    }

    pub(super) fn key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let bare = {
            use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
            event.key_without_modifiers()
        };
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let bare = event.logical_key.clone();
        let Some(name) = event_key(&bare, &event.logical_key, event.text.as_deref(), self.mods)
        else {
            return;
        };
        self.key_named(name, event.text.as_deref());
    }

    /// Text an input method committed, typed as a key without modifiers would type it. winit
    /// sends a commit only for text the input method composed (a dead key, a held key's accent
    /// menu, CJK), and then no key event for it, so nothing is typed twice.
    /// What an input method is composing, drawn in place by the box that has the keyboard (the
    /// palette's query, the settings' text box, the find box); its candidate window goes under
    /// that box.
    pub(super) fn ime_preedit(&mut self, text: String, cursor: Option<(usize, usize)>) {
        use mdshared_ui::textfield::Preedit;
        let pre = Preedit::new(text, cursor);
        // The palette and the settings say nothing of what changed inside: the tick does.
        let (shown, area) = if let Some(p) = self.ui.palette.as_mut() {
            self.ui.overlay_tick += 1;
            (p.palette.set_preedit(pre), Some(p.palette.field_rect()))
        } else if let Some(f) = self.ui.settings.as_mut() {
            self.ui.overlay_tick += 1;
            (f.set_preedit(pre), None)
        } else if self.ui.find_focused {
            (self.ui.find.set_preedit(pre), self.hit_rect(Hit::Find))
        } else {
            (false, None)
        };
        if shown {
            self.caret_reset();
            self.redraw();
        }
        if let (Some(r), Some(w)) = (area, &self.window) {
            w.set_ime_cursor_area(
                winit::dpi::LogicalPosition::new(r.x, r.y),
                winit::dpi::LogicalSize::new(r.w, r.h),
            );
        }
    }

    pub(super) fn ime_commit(&mut self, text: &str) {
        let Some(c) = text.chars().next() else {
            return;
        };
        let held = std::mem::take(&mut self.mods);
        self.key_named(
            KeyName::Char(c.to_lowercase().next().unwrap_or(c)),
            Some(text),
        );
        self.mods = held;
    }

    /// A pressed key by name, with the text it typed; split from [`key`](Self::key) so tests can
    /// drive it without a winit event.
    pub(super) fn key_named(&mut self, name: KeyName, typed: Option<&str>) {
        self.picture_click = None;
        let mods = self.mods;
        self.ui.tips.hide();
        self.ui.card = None;
        self.redraw();

        // A presentation takes the keyboard before anything else.
        if self.presenting() {
            self.present_key(name, mods, typed);
            return;
        }
        // The diagram view too: Escape closes it, and the keys a reader reaches for change its
        // size or show the whole of it.
        if self.ui.zoom.is_some() {
            let area = self.zoom_area();
            let centre = (area.cx(), area.cy());
            let used = match name {
                KeyName::Escape => {
                    self.close_zoom();
                    true
                }
                KeyName::Char('+') | KeyName::Char('=') => {
                    if let Some(view) = self.ui.zoom.as_mut() {
                        view.zoom_by(area, 1.0, centre);
                    }
                    true
                }
                KeyName::Char('-') | KeyName::Char('_') => {
                    if let Some(view) = self.ui.zoom.as_mut() {
                        view.zoom_by(area, -1.0, centre);
                    }
                    true
                }
                KeyName::Char('0') => {
                    if let Some(view) = self.ui.zoom.as_mut() {
                        view.fit(area);
                    }
                    true
                }
                _ => false,
            };
            if used {
                self.redraw();
            }
            return;
        }
        // The palette and the settings dialog take the keyboard before anything else.
        if self.ui.modal() {
            self.modal_key(name, typed);
            return;
        }
        // A menu takes the keyboard.
        if let Some(p) = self.ui.popup.as_mut() {
            match p.key(&name, mods) {
                Keyed::Chosen(act) => self.choose(act, true),
                Keyed::Close => self.ui.popup = None,
                Keyed::Nothing => {}
            }
            return;
        }
        // A dialog too.
        if let Some(d) = self.ui.dialog.as_ref() {
            let scroll = d.scroll;
            match name {
                KeyName::Escape | KeyName::Enter => self.close_dialog(),
                KeyName::Up => self.set_scroll(Scroller::Dialog, scroll - 40.0),
                KeyName::Down => self.set_scroll(Scroller::Dialog, scroll + 40.0),
                KeyName::PageUp => self.set_scroll(Scroller::Dialog, scroll - 300.0),
                KeyName::PageDown => self.set_scroll(Scroller::Dialog, scroll + 300.0),
                _ => {}
            }
            return;
        }
        if mods.alt && !mods.ctrl && matches!(name, KeyName::Left | KeyName::Right) {
            self.travel(name == KeyName::Left);
            return;
        }
        if self.ui.find_focused {
            self.ui.outline_focus = None;
        }
        if self.outline_key(&name, mods) {
            return;
        }
        if self.ui.find_focused && self.find_key(&name, mods, typed) {
            return;
        }
        if let Some(id) = keys::command_for(&name, mods) {
            self.command(id);
            return;
        }
        // Page keys.
        match (&name, mods.ctrl, mods.shift) {
            (KeyName::Home, ..) => self.ws.scroll_home(),
            (KeyName::End, ..) => self.ws.scroll_end(),
            (KeyName::Up, false, _) => self.ws.scroll_lines(-1.0),
            (KeyName::Down, false, _) => self.ws.scroll_lines(1.0),
            (KeyName::PageUp, ..) | (KeyName::Space, false, true) => self.ws.page_up(),
            (KeyName::PageDown, ..) | (KeyName::Space, false, false) => self.ws.page_down(),
            (KeyName::Char('a'), true, false) => self.ws.select_all(),
            (KeyName::Char('c'), true, false) | (KeyName::Char('\u{3}'), ..) => {
                self.copy();
                true
            }
            _ => false,
        };
    }

    /// Keys for the focused find box. True when the key was used.
    pub(super) fn find_key(&mut self, name: &KeyName, mods: Mods, typed: Option<&str>) -> bool {
        // The Mac's text keys (Command+arrows to the ends, Option+arrows by word).
        let (name, mods) = mdshared_ui::keys::text_key(name.clone(), mods);
        let name = &name;
        let f = &mut self.ui.find;
        let (word, extend) = (mods.ctrl, mods.shift);
        let changed = match (name, mods.ctrl) {
            (KeyName::Enter, _) => {
                if mods.shift {
                    self.ws.find_previous()
                } else {
                    self.ws.find_next()
                };
                return true;
            }
            (KeyName::Escape, _) => {
                self.escape();
                return true;
            }
            (KeyName::Left, _) => f.key(EditKey::Left, word, extend),
            (KeyName::Right, _) => f.key(EditKey::Right, word, extend),
            (KeyName::Home, _) => f.key(EditKey::Home, false, extend),
            (KeyName::End, _) => f.key(EditKey::End, false, extend),
            (KeyName::Backspace, _) => f.key(EditKey::Backspace, word, false),
            (KeyName::Delete, _) => f.key(EditKey::Delete, word, false),
            (KeyName::Char('a'), true) if !mods.alt => {
                f.select_all();
                false
            }
            (KeyName::Char('c'), true) if !mods.alt => {
                if f.has_selection() {
                    platform::set_clipboard_text(f.selected_text());
                }
                false
            }
            (KeyName::Char('x'), true) if !mods.alt => {
                if f.has_selection() {
                    platform::set_clipboard_text(f.selected_text());
                }
                f.delete_selection()
            }
            (KeyName::Char('v'), true) if !mods.alt => match platform::clipboard_text() {
                Some(t) => f.insert(&t),
                None => false,
            },
            (KeyName::Up | KeyName::Down | KeyName::PageUp | KeyName::PageDown, false) => {
                return false;
            }
            _ => {
                // Typed text, or a shortcut (`keys::types_text`: AltGr on Windows, Option on a
                // Mac types).
                let typed = typed.filter(|t| !t.chars().any(char::is_control));
                match typed {
                    Some(t) if mdshared_ui::keys::types_text(mods) => f.insert(t),
                    _ => return false,
                }
            }
        };
        if changed {
            self.find_changed();
        }
        self.caret_reset();
        true
    }
}

/// The key name of a key event. Characters sent as `KEYEVENTF_UNICODE` (on-screen keyboards, emoji
/// pickers, remapping tools) arrive as `Key::Unidentified` with the text only in the event, and a
/// sequence of several code points has no key name either: such text, when it holds no control
/// character and Ctrl and Alt are not held, becomes a character key, so it still reaches the boxes.
pub(super) fn event_key(
    bare: &winit::keyboard::Key,
    logical: &winit::keyboard::Key,
    text: Option<&str>,
    mods: Mods,
) -> Option<KeyName> {
    keys::key_name(bare)
        .or_else(|| keys::key_name(logical))
        .or_else(|| {
            let text = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))?;
            if mods.ctrl || mods.alt {
                return None;
            }
            let c = text.chars().next()?;
            Some(KeyName::Char(c.to_lowercase().next().unwrap_or(c)))
        })
}
