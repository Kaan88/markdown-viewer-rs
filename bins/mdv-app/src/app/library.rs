//! The notes library in the window, with writes dispatched to a worker.

use super::*;
use crate::menu::{Item, Menu};
use crate::notes::{LIBRARY_BUSY, LibraryWrite, MISSING, Pending, WriteError, Written};
use crate::ui::{Act, DialogKind, Hit, Popup, PopupKind};
use mdshared_app::library::order::Sort;
use mdshared_app::library::tree;
use std::io;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime};

#[cfg(test)]
type OpenLogPause = (mpsc::Sender<()>, mpsc::Receiver<()>);

#[cfg(test)]
thread_local! {
    pub(super) static REFUSE_OPEN_LOG_START: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static PAUSE_NEXT_OPEN_LOG: std::cell::RefCell<Option<OpenLogPause>> = const { std::cell::RefCell::new(None) };
}

pub(super) type LibraryIo = Arc<Mutex<()>>;

pub(super) struct OpenLog {
    dir: PathBuf,
    path: PathBuf,
    listed: Option<PathBuf>,
    when: SystemTime,
    proxy: Option<LoopProxy>,
    #[cfg(test)]
    pause: Option<OpenLogPause>,
}

pub(super) enum OpenLogWork {
    Open(OpenLog),
    Drain(LoopProxy),
}

impl OpenLog {
    fn write(self, io: &LibraryIo) -> Option<Wake> {
        #[cfg(test)]
        if let Some((entered, resume)) = self.pause {
            let _ = entered.send(());
            let _ = resume.recv_timeout(Duration::from_secs(5));
        }
        let note = match self.listed {
            Some(note) => note,
            None => {
                let library = mdshared_app::library::read(&self.dir);
                tree::listing(&library, &self.path)?.1.path.clone()
            }
        };
        let logged = retry_busy(
            || {
                let _local = io.lock().unwrap_or_else(|e| e.into_inner());
                mdshared_app::library::times::record_open_coordinated(&self.dir, &note, self.when)
            },
            |e| e.kind() == io::ErrorKind::WouldBlock,
        );
        Some(match logged {
            Ok(()) => Wake::LibraryLogged(self.dir),
            Err(why) => Wake::LibraryLog(crate::notes::open_not_logged(&why)),
        })
    }
}

/// How many opens wait for the library to be looked for; a launch names a few files.
const OPENS_KEPT: usize = 64;

fn spawn_library_work(work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("mdview-library-write".into())
        .spawn(work)
        .map(drop)
}

/// A competing write usually needs only a few milliseconds. Wait on the worker for up to
/// 750 ms, with a bounded number of attempts. No library or target guard is held while waiting.
fn retry_busy<T, E>(write: impl Fn() -> Result<T, E>, busy: impl Fn(&E) -> bool) -> Result<T, E> {
    for _ in 0..15 {
        match write() {
            Err(e) if busy(&e) => std::thread::sleep(Duration::from_millis(50)),
            result => return result,
        }
    }
    write()
}

impl App {
    /// Looks for the notes library on a helper thread: mdedit's settings file is read and the
    /// folder it names looked at there, and the answer comes back as [`Wake::Library`]. Until
    /// then the head offers no Notes face and there is no add (audit 4, E12: a folder on a share
    /// that does not answer held the first frame).
    pub(super) fn look_for_library(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        let settings = self.library_settings.clone();
        std::thread::spawn(move || {
            let found = crate::notes::find_library(settings.as_deref());
            let _ = proxy.send_event(Wake::Library(found));
        });
    }

    /// The loop is about to run (`run`): other threads can wake the window from now on, and it
    /// looks for the notes library. One call, so that a window is not given its proxy without
    /// the look; the test of the look drives this call, as `run` makes it (review of the audit 4
    /// fixes, W2).
    pub(super) fn loop_ready(&mut self, proxy: LoopProxy) {
        self.proxy = Some(proxy);
        self.look_for_library();
    }

    /// Where the notes library is, from [`look_for_library`](Self::look_for_library).
    pub(super) fn library_found(&mut self, found: crate::notes::Found) {
        if self.trace {
            let ms = self.started.elapsed().as_secs_f64() * 1e3;
            eprintln!("mdview: notes library looked for at {ms:.1} ms: {found:?}");
        }
        self.ui.notes.found(found);
        self.ws
            .set_library_offered(self.ui.notes.available && !self.exit);
        // The opens that came before the answer (the files of the launch) are logged now.
        self.library_looked = true;
        for (path, when) in std::mem::take(&mut self.opens_waiting) {
            self.log_open(&path, when);
        }
        if self.exit {
            self.drain_open_log();
        }
        if self.args.notes_face {
            self.ui.notes.show(true);
        }
        self.wants_frame = true;
    }

    /// A switch of the Files pane's head was clicked: 0 the files, 1 the notes library.
    pub(super) fn pane_face(&mut self, face: usize) {
        let on = face == 1;
        if self.ui.notes.on != on {
            self.ui.panes.files_scroll = 0.0;
        }
        self.ui.notes.show(on);
    }

    /// A click on row `i` of the Notes face: a group or section folds, a note opens.
    pub(super) fn notes_row(&mut self, i: usize) {
        let Some(row) = self.ui.notes.rows.get(i).cloned() else {
            return;
        };
        match row.kind {
            mdshared_app::library::tree::Kind::Note { path, missing, .. } => {
                if missing || !path.exists() {
                    self.ws.set_status(MISSING);
                } else {
                    let _ = self.ws.open(&path);
                }
            }
            _ => self.ui.notes.toggle(i),
        }
    }

    /// The Refresh button: the library is read again.
    pub(super) fn notes_refresh(&mut self) {
        self.ui.notes.load();
    }

    /// A tab opened `path`: when the library lists it, its open goes in the log of the
    /// library's folder (`opened.ini`, shared with mdedit). Only a successful write refreshes
    /// the "Last opened" sort. The log is written on a worker: it reads, writes and
    /// fsyncs (4 to 5 ms), and an open needs none of that on the window's thread. A file the
    /// library does not list writes nothing, so the log holds only notes. A log that cannot
    /// be written — its file is not the library apps' own (the toolkit's F17: it is left as
    /// it is, not replaced), or the folder refused — comes back as [`Wake::LibraryLog`] and
    /// the strip says so; the open itself stands.
    ///
    /// The open is logged whether or not the Notes face was ever shown: a library not read
    /// in this window yet is read on the worker, for its listing alone. An open that comes
    /// before the library has been looked for (a file of the launch) waits for the answer.
    pub(super) fn note_opened(&mut self, path: &Path) {
        if !self.exit {
            self.log_open(path, SystemTime::now());
        }
    }

    fn log_open(&mut self, path: &Path, now: SystemTime) {
        // The note as the library read here lists it; `None` when it was not read yet.
        let (dir, listed) = match self.ui.notes.library() {
            Some(library) => match tree::listing(library, path) {
                Some((_, entry)) => (library.dir.clone(), Some(entry.path.clone())),
                None => return,
            },
            None => match self.ui.notes.dir.clone() {
                Some(dir) => (dir, None),
                None => {
                    if !self.library_looked && self.opens_waiting.len() < OPENS_KEPT {
                        self.opens_waiting.push((path.to_path_buf(), now));
                    }
                    return;
                }
            },
        };
        if let Err(why) = self.queue_open_log(OpenLog {
            dir,
            path: path.to_path_buf(),
            listed,
            when: now,
            proxy: self.proxy.clone(),
            #[cfg(test)]
            pause: PAUSE_NEXT_OPEN_LOG.with(|pause| pause.borrow_mut().take()),
        }) {
            self.library_refusal(&crate::notes::open_not_logged(&why));
        }
    }

    fn library_io(&mut self) -> LibraryIo {
        self.library_io.get_or_insert_with(Default::default).clone()
    }

    /// A single worker drains opens in order. Waiting for work or for a local library edit
    /// uses none of an open's attempts to acquire the cross-process lock.
    fn queue_open_log(&mut self, open: OpenLog) -> io::Result<()> {
        let work = OpenLogWork::Open(open);
        let work = if let Some(queue) = &self.open_log {
            match queue.send(work) {
                Ok(()) => return Ok(()),
                Err(stopped) => stopped.0,
            }
        } else {
            work
        };
        self.open_log = None;
        #[cfg(test)]
        if REFUSE_OPEN_LOG_START.with(|refuse| refuse.replace(false)) {
            return Err(io::Error::other("test refused the thread"));
        }
        let io = self.library_io();
        let (queue, pending) = mpsc::channel();
        spawn_library_work(move || {
            for work in std::iter::once(work).chain(pending) {
                match work {
                    OpenLogWork::Open(mut open) => {
                        let proxy = open.proxy.take();
                        if let Some(wake) = open.write(&io)
                            && let Some(proxy) = proxy
                        {
                            proxy.send_event(wake);
                        }
                    }
                    OpenLogWork::Drain(proxy) => {
                        proxy.send_event(Wake::LibraryLogDrained);
                        break;
                    }
                }
            }
        })?;
        self.open_log = Some(queue);
        Ok(())
    }

    /// Stop accepting writes now and let the worker finish the history already in its queue.
    /// If the library lookup is still pending, its answer will queue the accepted startup opens
    /// before asking the worker to drain.
    pub(super) fn request_exit(&mut self) {
        if self.exit {
            return;
        }
        self.exit = true;
        self.disable_library_edits();
        if self.opens_waiting.is_empty() {
            self.drain_open_log();
        }
    }

    fn drain_open_log(&mut self) {
        if let Some(queue) = self.open_log.take()
            && let Some(proxy) = self.proxy.clone()
        {
            self.open_log_draining = queue.send(OpenLogWork::Drain(proxy)).is_ok();
        }
    }

    fn disable_library_edits(&mut self) {
        self.ui.notes.disable_edits();
        self.ui.notes_drag.cancel();
        self.ws.set_library_offered(false);
        self.ui.popup = None;
        if self.ui.palette.is_some() {
            self.close_palette();
        }
        if self
            .ui
            .dialog
            .as_ref()
            .is_some_and(|d| d.kind == DialogKind::AddToLibrary)
        {
            self.close_dialog();
        }
        self.redraw();
    }

    /// Put each refusal in the toast stack as it arrives. More than one can arrive
    /// between frames, so the latest workspace status alone cannot drive this stack.
    pub(super) fn library_refusal(&mut self, why: &str) {
        self.ws.warn(why);
        if let (Some(line), Some(until)) =
            (self.ws.status_line().cloned(), self.ws.status_expires())
        {
            // Each refusal describes a separate attempted write, even if the text matches.
            self.toasts.push(Note::of(&line), Some(until));
            self.toast_seen = Some(line);
            if self.exit {
                self.library_exit_notice_until = Some(until);
            }
        }
        self.redraw();
    }

    /// The sort button in the Notes face's head: the menu of sorts under it, a tick on the one
    /// the library is in (`Sort::ALL` by its label; the words are the toolkit's, and mdview's
    /// only language is English).
    pub(super) fn notes_sort_menu(&mut self) {
        if self.exit {
            return;
        }
        let Some(b) = self.hit_rect(Hit::NotesSort) else {
            return;
        };
        let sort = self.ui.notes.sort();
        let items: Vec<Item<Act>> = Sort::ALL
            .iter()
            .map(|&s| Item::new(Act::NotesSort(s), s.label()).checked(s == sort))
            .collect();
        let menu = Menu::new(items, b.right(), b.bottom() + crate::ui::MENU_GAP, true);
        self.show_popup(Popup::new(PopupKind::NotesSort, menu));
        self.ui.tips.hide();
    }

    /// A sort was picked: it is kept in the library's `library.ini` and the rows are built
    /// again in it.
    pub(super) fn notes_choose_sort(&mut self, sort: Sort) {
        if self.exit {
            return;
        }
        if self.library_writing {
            self.library_refusal(LIBRARY_BUSY);
        } else if let Some(write) = self.ui.notes.sort_write(sort) {
            self.start_library_write(write);
        }
    }

    /// The drop of the held note or group between the pane's rows: the group files are
    /// rewritten through the toolkit's writers, `library.ini` gets the group's place, and a
    /// refusal (a file that is not UTF-8 text, one that changed under the pane) is said in the
    /// status strip.
    pub(super) fn notes_apply_drop(
        &mut self,
        held: crate::notes::Held,
        place: mdshared_ui::dnd::Place,
    ) {
        if self.exit {
            return;
        }
        if let Some(write) = self.ui.notes.drop_write(&held, place.index()) {
            self.start_library_write(write);
        }
    }

    /// "Add this file to the notes library…" for the tab at `index`.
    pub(super) fn library_add(&mut self, index: usize) {
        if self.exit {
            return;
        }
        let Some(tab) = self.ws.tab(index) else {
            return;
        };
        if tab.is_untitled() || tab.is_missing() {
            self.ws.set_status(crate::notes::NEEDS_FILE);
            return;
        }
        let note = tab.path().to_path_buf();
        let Some(dir) = self.ui.notes.dir.clone() else {
            self.ws.set_status(crate::notes::NO_LIBRARY);
            return;
        };
        if !dir.is_dir() {
            self.ws.set_status(crate::notes::NO_FOLDER);
            return;
        }
        self.ui.notes.load();
        if let Some(title) = self.ui.notes.listed(&note) {
            self.ws.set_status(&crate::notes::already(&title));
            return;
        }
        let targets = self.ui.notes.targets();
        match targets.len() {
            0 => {
                let Some(file) = self.ui.notes.default_file() else {
                    return;
                };
                self.library_ask(file, "Notes".into(), note);
            }
            1 => {
                let (name, file) = targets.into_iter().next().unwrap_or_default();
                self.library_ask(file, name, note);
            }
            _ => {
                self.ui.notes.pending = Some(Pending {
                    file: PathBuf::new(),
                    note,
                    title: String::new(),
                    group: String::new(),
                });
                self.open_library_groups(&targets);
            }
        }
    }

    /// A group was picked in the menu of groups.
    pub(super) fn library_put_in(&mut self, i: usize) {
        if self.exit {
            return;
        }
        let Some(p) = self.ui.notes.pending.take() else {
            return;
        };
        if let Some((name, file)) = self.ui.notes.targets().into_iter().nth(i) {
            self.library_ask(file, name, p.note);
        }
    }

    /// Asks the first time, writes at once after it.
    fn library_ask(&mut self, file: PathBuf, group: String, note: PathBuf) {
        let title = mdshared_app::library::title_of(&note);
        self.ui.notes.pending = Some(Pending {
            file,
            note,
            title,
            group,
        });
        if self.ws.library_ok() {
            self.library_write();
        } else {
            self.open_dialog(DialogKind::AddToLibrary);
        }
    }

    /// Writes the file that waited for the answer.
    pub(super) fn library_write(&mut self) {
        if self.exit {
            return;
        }
        let Some(p) = self.ui.notes.pending.take() else {
            return;
        };
        if let Some(write) = self.ui.notes.put_write(p.file, p.note) {
            self.start_library_write(write);
        } else {
            self.library_refusal(crate::notes::NO_LIBRARY);
        }
    }

    fn start_library_write(&mut self, write: LibraryWrite) {
        if self.exit {
            return;
        }
        if self.library_writing {
            self.library_refusal(LIBRARY_BUSY);
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            // The inline harness has no event loop. It takes one nonblocking attempt.
            self.library_written(write());
            return;
        };
        self.library_writing = true;
        let io = self.library_io();
        if let Err(why) = spawn_library_work(move || {
            let result = retry_busy(
                || {
                    let _local = io.lock().unwrap_or_else(|e| e.into_inner());
                    write()
                },
                |e| matches!(e, WriteError::Busy),
            );
            proxy.send_event(Wake::LibraryWritten(result));
        }) {
            self.library_written(Err(WriteError::Refused(format!(
                "The library write could not start: {why}"
            ))));
        }
    }

    pub(super) fn library_written(&mut self, result: Result<Written, WriteError>) {
        self.library_writing = false;
        match result {
            Ok(Written::Unchanged) => {}
            Ok(Written::Sort(order)) => self.ui.notes.show_written_sort(order),
            Ok(Written::Reload) => self.ui.notes.load(),
            Ok(Written::Added { file, title }) => {
                self.ui.notes.load();
                let group = self.ui.notes.added_group(&file);
                self.ws.set_library_ok();
                self.ws.set_status_action(
                    &crate::notes::added(&title, &group),
                    NoteAction::Open(file),
                );
            }
            Ok(Written::DestinationOnly(why)) => {
                self.ui.notes.load();
                self.library_refusal(&why);
            }
            Err(why) => self.library_refusal(why.message()),
        }
        self.redraw();
    }

    /// The menu of groups, under the pointer.
    fn open_library_groups(&mut self, targets: &[(String, PathBuf)]) {
        let (x, y) = self.ui.mouse;
        let items: Vec<Item<Act>> = targets
            .iter()
            .enumerate()
            .map(|(i, (name, _))| {
                Item::new(Act::LibraryPut(i), name).icon(crate::chrome::glyph::BOOKMARK)
            })
            .collect();
        let menu = Menu::new(items, x.max(8.0), y.max(8.0), false);
        self.show_popup(Popup::new(PopupKind::Library, menu));
        self.ui.tips.hide();
    }

    /// For a shot: the question, as asked of the first document.
    pub(super) fn library_add_for_shot(&mut self) {
        if let Some(i) = self.ws.active() {
            self.library_add(i);
        }
    }

    /// For a shot: the menu of groups under the first tab.
    pub(super) fn library_groups_for_shot(&mut self) {
        if let Some(r) = self.hit_rect(Hit::Tab(0)) {
            self.ui.mouse = (r.x + 30.0, r.bottom() + 6.0);
        }
        self.library_add_for_shot();
    }

    /// For a shot: the menu of sorts under the head's button.
    pub(super) fn notes_sort_for_shot(&mut self) {
        if let Some(r) = self.hit_rect(Hit::NotesSort) {
            self.ui.mouse = (r.cx(), r.cy());
        }
        self.notes_sort_menu();
    }

    /// For a shot: the row of `title` held between the pane's rows (Manual sort), lifted one
    /// row with the pointer in the row above's top half, and there it stays: the drop line and
    /// the held row's ghost are what the shot shows.
    pub(super) fn notes_drag_for_shot(&mut self, title: &str) {
        let Some(i) = self
            .ui
            .notes
            .rows
            .iter()
            .position(|r| r.label == title)
            .filter(|&i| self.ui.notes.can_drag(i))
        else {
            eprintln!("mdview: no note {title} to hold in the Manual sort");
            return;
        };
        let Some(from) = self.hit_rect(Hit::NotesRow(i)) else {
            return;
        };
        // The press on the row, then the pointer one row up, in its top half: a place before
        // the row above (the pitch is 30 px, its top half 15, the threshold 4).
        self.ui.mouse = (from.cx(), from.cy());
        self.left_press();
        self.pointer_moved(from.cx(), from.cy() - 44.0);
    }
}
