//! Reading a tab's file and parsing it off the interface thread (audit P-01).
//!
//! **What runs where.** A window's workspace reads and parses on a worker (the toolkit's
//! `job::Job`, one thread per load): [`Workspace::open`] puts the tab up at once with the file's
//! name and an empty page, and the document arrives when the worker is done. A tab restored from
//! the session, or one whose document was dropped while it was idle, is read the same way when it
//! is shown, and so is a file read again (F5, the watcher, the editor's live text ended). A
//! `--shot` render and the tests read in-line, as before: there is no loop to wake.
//!
//! **What arrives.** The worker wakes the loop ([`Workspace::set_load_wake`]), which calls
//! [`Workspace::take_loads`]. A tab has at most one load under way: a newer one (another reload,
//! a reload after the file changed again) replaces it, and the older result is never shown. A tab
//! closed while its file is read takes its load with it. Text the editor sends (live text) is
//! newer than any file read, so it drops a load under way too ([`Tab::set_document`]).
//!
//! **Errors are what they were.** An open that cannot read the file opens nothing and says why:
//! the file is opened in-line first ([`check_readable`]), which is the read's own first step, and
//! a read that fails on the worker after that closes the tab again with the same message. A tab
//! shown for the first time whose file cannot be read shows a page saying so; a reload that
//! cannot read the file keeps the page and says why.
//!
//! **The first frame** waits for the active tab's document up to [`Workspace::wait_loads`]'s
//! deadline (the window's `LOAD_WAIT`), so a launch shows the page as it did, and a launch whose
//! file is slow to read shows the window with its tab while the read goes on.

use super::notes::NotesView;
use super::{Tab, Workspace, file_name};
use mdshared_app::job::Job;
use mdview::commands::strings;
use mdview::files::{FileStamp, LoadError, read_stable, stamp};
use mdview::place::ReadingPlace;
use mdview_core::{Document, parse_bytes};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

/// What a load is for, which says what is done with its result and with its error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    /// A file opened in a new tab. An error closes the tab again, shows `back_to` (the tab shown
    /// before) and says why, as an open that fails always did.
    Open { back_to: Option<PathBuf> },
    /// A tab shown for the first time, or again after its document was dropped. An error is the
    /// page.
    Load,
    /// The file read again, keeping the reader's place. An error keeps the page and says why.
    Reload { manual: bool },
}

/// A file read and parsed, or why not.
pub(super) enum Read {
    Done {
        /// Boxed: the other answers are small.
        document: Box<Document>,
        /// The file's bytes, for the source a presentation keeps (`Workspace::install`).
        bytes: Vec<u8>,
        stamp: FileStamp,
    },
    Failed {
        error: LoadError,
        /// What the file looks like after the failed read: `Missing` when it is gone.
        now: FileStamp,
    },
    /// The load was replaced before it parsed: nobody will look at it.
    Dropped,
}

/// Reads `path` and parses it with the notes as `notes` knows them. Runs on the worker, or
/// in-line for a shot and the tests. `held` runs after the read (a test's hold); `dropped` is
/// asked between the read and the parse.
pub(super) fn read(
    path: &Path,
    notes: &NotesView,
    folder_open: bool,
    held: &dyn Fn(),
    dropped: &dyn Fn() -> bool,
) -> Read {
    let loaded = read_stable(path);
    held();
    match loaded {
        Ok(_) if dropped() => Read::Dropped,
        Ok(loaded) => Read::Done {
            document: Box::new(notes.parse(folder_open, path, &loaded.bytes)),
            bytes: loaded.bytes,
            stamp: loaded.stamp,
        },
        Err(error) => Read::Failed {
            error,
            now: stamp(path),
        },
    }
}

/// The first step of a read, done in-line by an open: the file opens and is not over the size
/// limit. What it refuses is what the read would refuse, in the read's own words, so an open that
/// fails says what it always said and opens no tab.
pub(super) fn check_readable(path: &Path) -> Result<(), LoadError> {
    let io = |e: std::io::Error| LoadError::Io(e.to_string());
    let file = std::fs::File::open(path).map_err(io)?;
    let meta = file.metadata().map_err(io)?;
    // Off Windows a folder opens like a file and fails at the read: refused here, in the
    // read's words, so no tab opens for it.
    if !meta.is_file() {
        let kind = match meta.is_dir() {
            true => std::io::ErrorKind::IsADirectory,
            false => std::io::ErrorKind::InvalidInput,
        };
        return Err(io(kind.into()));
    }
    if meta.len() > mdview_core::limits::MAX_FILE_BYTES as u64 {
        return Err(LoadError::TooLarge);
    }
    Ok(())
}

/// A load under way for one tab. Dropping it (the tab closed, a newer load replaced it) asks the
/// worker to stop before it parses; its result is never looked at.
pub(super) struct Pending {
    kind: Kind,
    job: Job<Read>,
    /// The file changed while this load was under way: when it arrives the file is looked at
    /// again, and read again if it is not what was read.
    stale: bool,
}

impl Pending {
    /// The watcher saw a change while the file was read.
    pub(super) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// What the load is for.
    pub(super) fn kind(&self) -> Kind {
        self.kind.clone()
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

/// How the workspace loads, and what a finished load rings.
pub(super) struct Loads {
    /// Loads run on a worker. Off for a `--shot` render and the tests, which read in-line.
    background: bool,
    signal: Arc<Signal>,
    /// Holds the workers back after their read, for the tests.
    #[cfg(test)]
    gate: Option<Arc<Gate>>,
    /// Loads started, for the gate's numbers.
    #[cfg(test)]
    started: usize,
}

impl Loads {
    pub(super) fn new(background: bool) -> Loads {
        Loads {
            background,
            signal: Arc::new(Signal::default()),
            #[cfg(test)]
            gate: None,
            #[cfg(test)]
            started: 0,
        }
    }
    /// Files are read on a worker.
    pub(super) fn in_background(&self) -> bool {
        self.background
    }
}

/// What a worker rings when it ends: a count the first frame waits on, and the loop's wake, set
/// once the loop exists (a load started before then is taken by the first frame's wait).
#[derive(Default)]
struct Signal {
    ended: Mutex<u64>,
    changed: Condvar,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Signal {
    fn ring(&self) {
        *lock(&self.ended) += 1;
        self.changed.notify_all();
        let wake = lock(&self.wake).clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// Holds each worker after its read until the test lets it go, by the order the loads were
/// started in (from 1). A worker held longer than ten seconds goes on, so a test that forgot one
/// fails instead of hanging.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Gate {
    open: Mutex<(bool, Vec<usize>)>,
    changed: Condvar,
    /// The loads that have read their file and reached the gate.
    held: Mutex<Vec<usize>>,
}

#[cfg(test)]
impl Gate {
    fn wait(&self, n: usize) {
        lock(&self.held).push(n);
        let until = Instant::now() + std::time::Duration::from_secs(10);
        let mut open = lock(&self.open);
        while !(open.0 || open.1.contains(&n)) {
            let now = Instant::now();
            if now >= until {
                return;
            }
            open = match self.changed.wait_timeout(open, until - now) {
                Ok((g, _)) => g,
                Err(e) => e.into_inner().0,
            };
        }
    }

    /// Lets the `n`-th load go on.
    pub(crate) fn release(&self, n: usize) {
        lock(&self.open).1.push(n);
        self.changed.notify_all();
    }

    /// Lets every load go on, now and from now on.
    pub(crate) fn release_all(&self) {
        lock(&self.open).0 = true;
        self.changed.notify_all();
    }
}

impl Tab {
    /// The tab's file is being read: its document (or its new text) is on the way.
    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    /// The tab's first read, as a newly opened file, is under way: the file is counted as
    /// opened when it arrives.
    pub(super) fn is_opening(&self) -> bool {
        (self.pending.as_ref()).is_some_and(|p| matches!(p.kind, Kind::Open { .. }))
    }
}

impl Workspace {
    /// [`from_session`](Self::from_session) for a window: from the start, files are read and
    /// parsed on a worker. Call [`set_load_wake`](Self::set_load_wake) once the loop exists.
    pub fn from_session_in_background(
        saved: mdview::session::Session,
        session_path: Option<PathBuf>,
    ) -> Workspace {
        Workspace::starting(saved, session_path, true)
    }

    /// Wakes the loop when a load is done; then call [`take_loads`](Self::take_loads).
    pub fn set_load_wake(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        *lock(&self.loads.signal.wake) = Some(Arc::new(wake));
    }

    /// Takes in every load that is done. True if any tab changed.
    pub fn take_loads(&mut self) -> bool {
        let mut any = false;
        'scan: loop {
            for index in 0..self.tabs.len() {
                let Some(pending) = self.tabs[index].pending.as_ref() else {
                    continue;
                };
                let finished = if let Some(read) = pending.job.take() {
                    Some(Some(read))
                } else {
                    #[cfg(test)]
                    tests::after_empty_poll(&pending.job);
                    pending.job.finished()
                };
                let read = match finished {
                    Some(Some(read)) => read,
                    // Ended with no result (it panicked, in a build that does not abort): the
                    // tab must not wait for ever.
                    Some(None) => Read::Failed {
                        error: LoadError::Io("The file could not be read".to_string()),
                        now: FileStamp::Missing,
                    },
                    None => continue,
                };
                let Some(pending) = self.tabs[index].pending.take() else {
                    continue;
                };
                self.apply(index, pending.kind.clone(), read, pending.stale);
                any = true;
                // The tabs may have moved (an open that failed closes its tab).
                continue 'scan;
            }
            return any;
        }
    }

    /// Waits until the active tab's document is there, or `deadline`: the first frame's wait.
    /// Takes in every load that is done on the way. True if the active tab is not loading.
    pub fn wait_loads(&mut self, deadline: Instant) -> bool {
        let signal = Arc::clone(&self.loads.signal);
        // Held while looking: a worker that ends meanwhile rings after the wait has begun.
        let mut ended = lock(&signal.ended);
        loop {
            self.take_loads();
            if !self.active_tab().is_some_and(Tab::is_loading) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            ended = match signal.changed.wait_timeout(ended, deadline - now) {
                Ok((g, _)) => g,
                Err(e) => e.into_inner().0,
            };
        }
    }

    /// For a `--shot`: the active tab as it is while its document is read, its name on the tab
    /// and its page empty. The read is never taken in.
    pub fn show_loading(&mut self) {
        let Some(index) = self.active else {
            return;
        };
        let height = self.viewport_height();
        let tab = &mut self.tabs[index];
        if tab.untitled.is_some() {
            return;
        }
        tab.drop_view(self.renderer.page_layout(), height);
        tab.doc = None;
        let path = tab.path.clone();
        self.tabs[index].pending = self.spawn(&path, Kind::Load);
        self.dirty = true;
    }

    /// Reads tab `index`'s file for `kind`: on a worker in a window, which replaces a load under
    /// way, otherwise now. True when a load was started, or the in-line one took a document.
    pub(super) fn start_load(&mut self, index: usize, kind: Kind) -> bool {
        let Some(tab) = self.tabs.get(index) else {
            return false;
        };
        let path = tab.path.clone();
        if self.loads.background
            && let Some(pending) = self.spawn(&path, kind.clone())
        {
            self.tabs[index].pending = Some(pending);
            return true;
        }
        self.load_inline(index, kind)
    }

    /// Finishes tab `index`'s load now, in-line, for what needs the document at once (Back to a
    /// closed file, a backlink, a search result, a presentation). A load under way is replaced.
    /// Nothing happens to a tab that has its document and no load under way.
    pub(super) fn load_now(&mut self, index: usize) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let kind = match tab.pending.take() {
            Some(pending) => pending.kind.clone(),
            None if tab.doc.is_none() => Kind::Load,
            None => return,
        };
        self.load_inline(index, kind);
    }

    fn load_inline(&mut self, index: usize, kind: Kind) -> bool {
        let path = self.tabs[index].path.clone();
        self.tabs[index].pending = None;
        let notes = self.notes.view();
        let folder_open = self.session.folder.is_some();
        let read = read(&path, &notes, folder_open, &|| {}, &|| false);
        self.apply(index, kind, read, false)
    }

    /// Starts a worker reading `path`. `None` when no thread could be made: the caller reads
    /// in-line then.
    pub(super) fn spawn(&mut self, path: &Path, kind: Kind) -> Option<Pending> {
        let notes = self.notes.view();
        let folder_open = self.session.folder.is_some();
        let signal = Arc::clone(&self.loads.signal);
        let owned = path.to_path_buf();
        let held = self.hold();
        let job = Job::start(
            move || signal.ring(),
            move |cancel, _| read(&owned, &notes, folder_open, &held, &|| cancel.cancelled()),
        );
        match job {
            Ok(job) => Some(Pending {
                kind,
                job,
                stale: false,
            }),
            Err(e) => {
                eprintln!("mdview: could not start a thread to read the file: {e}");
                None
            }
        }
    }

    /// Takes `read` into tab `index` as `kind` says. True when the tab took a document.
    fn apply(&mut self, index: usize, kind: Kind, read: Read, stale: bool) -> bool {
        // A change seen while a read that then failed was under way (a save caught half
        // done fails as "still changing"): the watcher's wake for it is spent, so the file
        // is read once more here, while it is still there. The new read is not stale, so it
        // is not read a third time unless the watcher sees another change.
        if stale
            && matches!(kind, Kind::Load | Kind::Reload { .. })
            && matches!(read, Read::Failed { .. })
            && stamp(&self.tabs[index].path) != FileStamp::Missing
        {
            return self.start_load(index, kind);
        }
        let took = match (kind, read) {
            (_, Read::Dropped) => return false,
            (
                kind @ (Kind::Open { .. } | Kind::Load),
                Read::Done {
                    document, stamp, ..
                },
            ) => {
                self.first_document(index, *document, stamp);
                // The open is an open now that the file was read: Recent and the library's
                // log of opens take it.
                if matches!(kind, Kind::Open { .. }) {
                    let path = self.tabs[index].path.clone();
                    self.count_open(&path);
                    self.persist();
                }
                true
            }
            (
                Kind::Reload { manual },
                Read::Done {
                    document,
                    bytes,
                    stamp,
                },
            ) => {
                self.install_document(index, *document, &bytes, stamp, manual, false);
                true
            }
            (Kind::Load, Read::Failed { error, now }) => {
                let tab = &mut self.tabs[index];
                let missing = now == FileStamp::Missing;
                let why = if missing {
                    strings::FILE_NOT_FOUND.to_string()
                } else {
                    error.to_string()
                };
                let text = format!("# {}\n\n{why}\n", file_name(&tab.path));
                tab.missing = missing;
                tab.set_document(parse_bytes(text.as_bytes()), now);
                self.dirty = true;
                false
            }
            (Kind::Open { back_to }, Read::Failed { error, .. }) => {
                let path = self.tabs[index].path.clone();
                if self.active == Some(index) {
                    let back = back_to.and_then(|p| self.tabs.iter().position(|t| t.path == p));
                    if let Some(back) = back {
                        self.activate(back);
                    }
                }
                self.remove_tab(index);
                self.message(&format!("{}: {error}", path.display()));
                false
            }
            (Kind::Reload { manual }, Read::Failed { error, now }) => {
                let tab = &mut self.tabs[index];
                let text = if now == FileStamp::Missing {
                    tab.stamp = FileStamp::Missing;
                    tab.missing = true;
                    strings::FILE_DELETED.to_string()
                } else {
                    format!("{}: {error}", tab.path.display())
                };
                if manual || self.active == Some(index) {
                    self.message(&text);
                }
                self.dirty = true;
                false
            }
        };
        // The file changed again while it was read: read it again if it is not what was read.
        if took && stale {
            let tab = &self.tabs[index];
            if stamp(&tab.path) != tab.stamp {
                self.reload_tab(index, false);
            }
        }
        took
    }

    /// A tab's first document (or its first since it was dropped): where the reader left the
    /// file is among the session's places, and a find in the find box runs on it.
    pub(super) fn first_document(&mut self, index: usize, document: Document, stamp: FileStamp) {
        let place = self.session.places.get(&self.tabs[index].path);
        let tab = &mut self.tabs[index];
        if let Some(place) = place.and_then(ReadingPlace::from_setting) {
            tab.keep = Some(place.resolve(&document));
        }
        tab.missing = false;
        tab.set_document(document, stamp);
        if self.active == Some(index) {
            if let Some(doc) = tab.doc.as_ref() {
                self.renderer.clear_details();
                for (&block, &open) in &tab.details {
                    self.renderer.set_details(doc, block, open);
                }
            }
            if !self.find.query.is_empty() {
                self.refind();
                self.reveal_current();
            }
        }
        self.dirty = true;
    }

    /// What a worker does after its read: nothing, but in a test that holds it.
    #[cfg(not(test))]
    fn hold(&mut self) -> Box<dyn Fn() + Send> {
        Box::new(|| {})
    }

    #[cfg(test)]
    fn hold(&mut self) -> Box<dyn Fn() + Send> {
        self.loads.started += 1;
        let n = self.loads.started;
        match self.loads.gate.clone() {
            Some(gate) => Box::new(move || gate.wait(n)),
            None => Box::new(|| {}),
        }
    }

    /// Holds every worker started from now on after its read until the test lets it go, and
    /// turns on loading in the background.
    #[cfg(test)]
    pub(crate) fn hold_loads(&mut self) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        self.loads.background = true;
        self.loads.gate = Some(Arc::clone(&gate));
        gate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdview::files::canonical_or_absolute;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    type PollHook = Option<Box<dyn FnOnce(&Job<Read>)>>;
    thread_local! {
        static POLL_HOOK: std::cell::RefCell<PollHook> = const { std::cell::RefCell::new(None) };
    }

    // Finish the worker between the initially empty take and the completion check.
    pub(super) fn after_empty_poll(job: &Job<Read>) {
        if let Some(f) = POLL_HOOK.with(|slot| slot.borrow_mut().take()) {
            f(job);
        }
    }

    static NEXT: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("mdview-load-{name}-{}-{n}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        canonical_or_absolute(&dir)
    }

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn workspace() -> Workspace {
        let mut ws = Workspace::new(None);
        ws.set_viewport(800, 600, 1.0);
        ws
    }

    fn text(ws: &Workspace) -> String {
        ws.active_document()
            .map(|d| d.text.clone())
            .unwrap_or_default()
    }

    /// Takes in loads until no tab is loading, five seconds at most.
    fn arrive(ws: &mut Workspace) {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            ws.take_loads();
            if !ws.tabs().iter().any(Tab::is_loading) {
                return;
            }
            assert!(Instant::now() < until, "a load never arrived");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until `n` workers have ended, five seconds at most.
    fn ended(ws: &Workspace, n: u64) {
        let until = Instant::now() + Duration::from_secs(5);
        while *lock(&ws.loads.signal.ended) < n {
            assert!(Instant::now() < until, "worker {n} never ended");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    impl Gate {
        /// Waits until the `n`-th load has read its file and is held, five seconds at most.
        fn wait_held(&self, n: usize) {
            let until = Instant::now() + Duration::from_secs(5);
            while !lock(&self.held).contains(&n) {
                assert!(Instant::now() < until, "load {n} was never started");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn an_open_shows_the_tab_at_once_and_the_document_after() {
        let dir = temp_dir("open");
        let path = write(&dir, "slow.md", "# Slow\n\nIts text.\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        let index = ws.open(&path).unwrap();
        gate.wait_held(1);
        assert_eq!(ws.labels()[index], "slow.md", "the tab has the file's name");
        assert!(ws.tabs()[index].is_loading());
        assert!(ws.active_document().is_none(), "the read is held");
        assert!(
            ws.paint(800, 600, 1.0).is_none(),
            "a frame, with an empty page"
        );
        assert!(!ws.take_loads(), "nothing is done yet");
        gate.release(1);
        arrive(&mut ws);
        assert!(text(&ws).contains("Its text."));
        assert!(ws.paint(800, 600, 1.0).is_some());
        assert!(ws.recents().iter().any(|p| p == &path));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_open_finishing_during_the_poll_keeps_its_tab_and_document() {
        let dir = temp_dir("poll-race");
        let path = write(&dir, "arrives.md", "# Arrives during the poll\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&path).unwrap();
        gate.wait_held(1);
        assert!(!ws.take_loads());
        POLL_HOOK.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |job| {
                gate.release(1);
                let deadline = Instant::now() + Duration::from_secs(5);
                while job.running() {
                    assert!(Instant::now() < deadline, "the read did not finish");
                    std::thread::yield_now();
                }
            }));
        });
        assert!(ws.take_loads());
        assert_eq!(ws.tab_count(), 1, "a successful read must keep the tab");
        assert!(text(&ws).contains("Arrives during the poll"));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_reload_replaces_one_under_way() {
        let dir = temp_dir("reload");
        let path = write(&dir, "doc.md", "# One\n");
        let mut ws = workspace();
        ws.open(&path).unwrap();
        let gate = ws.hold_loads();
        std::fs::write(&path, "# Two, the older read\n").unwrap();
        assert!(ws.reload());
        gate.wait_held(1);
        std::fs::write(&path, "# Three, the newer read, longer\n").unwrap();
        assert!(ws.reload());
        gate.wait_held(2);
        gate.release(2);
        arrive(&mut ws);
        assert!(text(&ws).contains("Three"));
        // The older read ends after the newer one: it is never shown.
        gate.release(1);
        ended(&ws, 2);
        assert!(!ws.take_loads());
        assert!(text(&ws).contains("Three"), "{}", text(&ws));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tab_closed_while_its_file_is_read_takes_nothing() {
        let dir = temp_dir("closed");
        let a = write(&dir, "a.md", "# A\n\nThe first file.\n");
        let b = write(&dir, "b.md", "# B\n\nThe second file.\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&a).unwrap();
        gate.wait_held(1);
        assert!(ws.close(0));
        // Another file in the same place among the tabs.
        assert_eq!(ws.open(&b), Ok(0));
        gate.wait_held(2);
        gate.release(1);
        ended(&ws, 1);
        assert!(!ws.take_loads(), "the closed tab's read is dropped");
        assert!(ws.tabs()[0].is_loading() && ws.active_document().is_none());
        gate.release(2);
        arrive(&mut ws);
        assert!(text(&ws).contains("The second file."), "{}", text(&ws));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reload_on_the_worker_keeps_the_reading_position() {
        let dir = temp_dir("place");
        let body: String = (0..200)
            .map(|i| format!("Body paragraph number {i} with some words.\n\n"))
            .collect();
        let path = write(&dir, "doc.md", &format!("# Title\n\n{body}"));
        let mut ws = workspace();
        ws.open(&path).unwrap();
        ws.paint(800, 600, 1.0).unwrap();
        let target = "Body paragraph number 100 ";
        let y_of = |ws: &Workspace| {
            let doc = ws.active_document().unwrap();
            let block = doc.block_at(doc.text.find(target).unwrap() as u32).unwrap();
            ws.layout().unwrap().y_of(doc, block).unwrap()
        };
        let before = y_of(&ws);
        assert!(ws.scroll_to(before));
        let offset = ws.scroll() - before;
        let scrolled = ws.scroll();

        let gate = ws.hold_loads();
        let extra: String = (0..10)
            .map(|i| format!("Inserted paragraph number {i} with some words.\n\n"))
            .collect();
        std::fs::write(&path, format!("# Title\n\n{extra}{body}")).unwrap();
        assert!(ws.check_changed(), "the watcher's change starts a reload");
        gate.wait_held(1);
        // While the file is read the page is the old one, where it was.
        ws.paint(800, 600, 1.0).unwrap();
        assert!(!text(&ws).contains("Inserted"));
        assert_eq!(ws.scroll(), scrolled);
        gate.release(1);
        arrive(&mut ws);
        ws.paint(800, 600, 1.0).unwrap();
        assert!(text(&ws).contains("Inserted"));
        let after = y_of(&ws);
        assert!(after > before + 100.0, "the block moved down the page");
        assert!(
            (ws.scroll() - (after + offset)).abs() <= 1.0,
            "scroll {} follows the block to {after}",
            ws.scroll()
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_seen_while_the_file_is_read_is_read_after() {
        let dir = temp_dir("stale");
        let path = write(&dir, "doc.md", "# Before\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&path).unwrap();
        gate.wait_held(1);
        // The file changes after the worker read it, before what it read arrives.
        std::fs::write(&path, "# After, which is longer than before\n").unwrap();
        ws.check_changed();
        gate.release_all();
        arrive(&mut ws);
        assert!(text(&ws).contains("After"), "{}", text(&ws));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_frame_waits_for_the_document_until_its_deadline() {
        let dir = temp_dir("wait");
        let path = write(&dir, "doc.md", "# Waited for\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&path).unwrap();
        gate.wait_held(1);
        let soon = Instant::now() + Duration::from_millis(30);
        assert!(
            !ws.wait_loads(soon),
            "the deadline passes with the read held"
        );
        assert!(ws.active_document().is_none());
        let releaser = Arc::clone(&gate);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            releaser.release(1);
        });
        assert!(ws.wait_loads(Instant::now() + Duration::from_secs(5)));
        assert!(text(&ws).contains("Waited for"));
        thread.join().unwrap();
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_line_asked_for_while_the_file_is_read_is_gone_to_after() {
        let dir = temp_dir("line");
        let body: String = (0..300)
            .map(|i| format!("Body paragraph number {i} with some words.\n\n"))
            .collect();
        let path = write(&dir, "doc.md", &format!("# Title\n\n{body}"));
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&path).unwrap();
        // Paragraph 150 is on line 303, as the editor would ask for it.
        assert!(!ws.scroll_to_line(303), "nothing to scroll yet");
        gate.release_all();
        arrive(&mut ws);
        ws.paint(800, 600, 1.0).unwrap();
        while ws.refine(Duration::from_millis(50)) {}
        ws.paint(800, 600, 1.0).unwrap();
        // As `scroll_to_line` puts it when the page is there: the block a margin below the top.
        let doc = ws.active_document().unwrap();
        let at = doc.text.find("Body paragraph number 150 ").unwrap();
        let block = doc.block_at(at as u32).unwrap();
        let y = ws.layout().unwrap().y_of(doc, block).unwrap() - ws.scroll();
        assert!(
            (y - super::super::JUMP_MARGIN).abs() <= 6.0,
            "the block is at {y}"
        );
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn errors_are_shown_as_before() {
        let dir = temp_dir("errors");
        let a = write(&dir, "a.md", "# A\n");
        let b = write(&dir, "b.md", "# B\n");
        let gone = dir.join("gone.md");
        let mut ws = workspace();
        ws.open(&a).unwrap();
        ws.open(&b).unwrap();
        let gate = ws.hold_loads();
        gate.release_all();

        // An open the file refuses: no tab, the same words as an in-line open.
        let mut inline = workspace();
        let expected = inline.open(&gone).unwrap_err();
        assert_eq!(ws.open(&gone), Err(expected.clone()));
        assert_eq!(ws.tab_count(), 2);
        assert_eq!(ws.status(Instant::now()), Some(expected.as_str()));

        // A read that fails on the worker after the open's check: the tab goes, the one shown
        // before comes back, and the status says why.
        let c = write(&dir, "c.md", "# C\n");
        ws.activate(0);
        let index = ws.open(&c).unwrap();
        ws.tabs[index].pending = None;
        let failed = Read::Failed {
            error: LoadError::StillChanging,
            now: stamp(&c),
        };
        let back_to = Some(ws.tabs[0].path.clone());
        assert!(!ws.apply(index, Kind::Open { back_to }, failed, false));
        assert_eq!(ws.tab_count(), 2);
        assert_eq!(ws.active(), Some(0));
        let why = format!("{}: {}", c.display(), LoadError::StillChanging);
        assert_eq!(ws.status(Instant::now()), Some(why.as_str()));

        // A tab shown again after its document was dropped, whose file is gone: the page says so.
        ws.activate(0);
        assert_eq!(
            ws.drop_idle(Instant::now() + Duration::from_secs(1), Duration::ZERO),
            1
        );
        std::fs::remove_file(&b).unwrap();
        ws.activate(1);
        arrive(&mut ws);
        assert!(ws.tabs()[1].is_missing());
        assert!(text(&ws).contains(strings::FILE_NOT_FOUND));
        _ = std::fs::remove_dir_all(&dir);
    }

    /// An open's first look refuses what is not a file, so no tab opens for a folder. On
    /// Windows a folder does not open at all, so there this passes without the `is_file`
    /// check too; the check is for Linux and macOS.
    #[test]
    fn a_folder_is_not_readable_as_a_file() {
        let dir = temp_dir("folder");
        assert!(check_readable(&dir).is_err());
        let mut ws = workspace();
        let gate = ws.hold_loads();
        gate.release_all();
        assert!(ws.open(&dir).is_err());
        assert_eq!(ws.tab_count(), 0);
        _ = std::fs::remove_dir_all(&dir);
    }

    /// Release review 4: the watcher saw a change while a read was under way (its wake is
    /// spent on marking that read stale), and the read then failed — a save caught half
    /// done. The file is read once more while it is still there. Undone, the page kept the
    /// old text (a reload) or the error (a first load) until something else changed.
    #[test]
    fn a_change_seen_during_a_read_that_failed_is_read_once_more() {
        let dir = temp_dir("stale-failed");
        let path = write(&dir, "doc.md", "# Before\n");
        let mut ws = workspace();
        ws.open(&path).unwrap();
        let gate = ws.hold_loads();
        gate.release_all();
        std::fs::write(&path, "# After the save, longer\n").unwrap();
        let failed = || Read::Failed {
            error: LoadError::StillChanging,
            now: stamp(&path),
        };
        // A reload: read again, and the page is the saved text.
        ws.apply(0, Kind::Reload { manual: false }, failed(), true);
        assert!(ws.tabs()[0].is_loading(), "the file is read once more");
        arrive(&mut ws);
        assert!(text(&ws).contains("After the save"), "{}", text(&ws));
        // A first load: the page is the file, not the error.
        ws.tabs[0].doc = None;
        ws.apply(0, Kind::Load, failed(), true);
        arrive(&mut ws);
        assert!(text(&ws).contains("After the save"), "{}", text(&ws));
        // No change was seen: the failure stands, as before.
        let started = ws.loads.started;
        ws.apply(0, Kind::Reload { manual: false }, failed(), false);
        assert_eq!(ws.loads.started, started, "nothing is read again");
        // The file is gone: nothing to read again, and the tab says so.
        std::fs::remove_file(&path).unwrap();
        let gone = Read::Failed {
            error: LoadError::Io("gone".into()),
            now: FileStamp::Missing,
        };
        ws.apply(0, Kind::Reload { manual: false }, gone, true);
        assert_eq!(ws.loads.started, started);
        assert!(ws.tabs()[0].is_missing());
        _ = std::fs::remove_dir_all(&dir);
    }

    /// F5 on a tab whose first read is still under way starts the read again. Undone, F5
    /// did nothing and the held read's older text was the one shown.
    #[test]
    fn f5_on_a_tab_still_loading_restarts_its_read() {
        let dir = temp_dir("f5-loading");
        let path = write(&dir, "doc.md", "# One\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&path).unwrap();
        gate.wait_held(1);
        std::fs::write(&path, "# Two, read by the restart\n").unwrap();
        assert!(ws.reload());
        assert_eq!(ws.loads.started, 2, "a second read was started");
        assert!(ws.tabs()[0].is_opening(), "still the open's read");
        gate.wait_held(2);
        gate.release(2);
        arrive(&mut ws);
        assert!(text(&ws).contains("Two"), "{}", text(&ws));
        // The first read ends after: never shown.
        gate.release(1);
        ended(&ws, 2);
        assert!(!ws.take_loads());
        assert!(text(&ws).contains("Two"), "{}", text(&ws));
        _ = std::fs::remove_dir_all(&dir);
    }

    /// The editor's live text for a tab whose file is still being read is taken, and the
    /// read is let go: the text is newer than the file. Undone, `live_text` answered false
    /// and the text was dropped.
    #[test]
    fn live_text_for_a_tab_still_loading_is_taken_and_ends_the_read() {
        let dir = temp_dir("live-loading");
        let path = write(&dir, "doc.md", "# From the file\n");
        let mut ws = workspace();
        let gate = ws.hold_loads();
        ws.open(&path).unwrap();
        gate.wait_held(1);
        assert!(ws.live_text(&path, "# From the editor\n".into(), None));
        assert!(!ws.tabs()[0].is_loading(), "the file's read is let go");
        ws.apply_live();
        assert!(text(&ws).contains("From the editor"), "{}", text(&ws));
        assert!(ws.recents().iter().any(|p| p == &path), "it was opened");
        // The read that was under way ends: its text never replaces the editor's.
        gate.release_all();
        ended(&ws, 1);
        assert!(!ws.take_loads());
        assert!(text(&ws).contains("From the editor"), "{}", text(&ws));
        _ = std::fs::remove_dir_all(&dir);
    }

    /// An open whose read fails on the worker was never an open: it is not in Recent and
    /// the library's log is not told. One that arrives is both, once. Undone (counted when
    /// the tab is made), the failed file was in Recent and told as opened.
    #[test]
    fn an_open_counts_when_its_file_was_read_and_a_failed_one_never_does() {
        use crate::workspace::NoteEvent;
        let dir = temp_dir("counted");
        let bad = write(&dir, "bad.md", "# Bad\n");
        let good = write(&dir, "good.md", "# Good\n");
        let mut ws = workspace();
        let (tx, rx) = std::sync::mpsc::channel();
        ws.set_note_events(move |e| _ = tx.send(e));
        let gate = ws.hold_loads();
        let index = ws.open(&bad).unwrap();
        assert!(rx.try_recv().is_err(), "not told before the file is read");
        ws.tabs[index].pending = None;
        let failed = Read::Failed {
            error: LoadError::StillChanging,
            now: stamp(&bad),
        };
        ws.apply(index, Kind::Open { back_to: None }, failed, false);
        assert_eq!(ws.tab_count(), 0);
        assert!(
            !ws.recents().iter().any(|p| p == &bad),
            "{:?}",
            ws.recents()
        );
        assert!(rx.try_recv().is_err(), "a failed open is not told");
        gate.release_all();
        ws.open(&good).unwrap();
        arrive(&mut ws);
        assert!(ws.recents().iter().any(|p| p == &good));
        assert_eq!(rx.try_recv(), Ok(NoteEvent::Opened(good.clone())));
        assert!(rx.try_recv().is_err(), "told once");
        _ = std::fs::remove_dir_all(&dir);
    }

    /// Release review 3: what there was to tell before a sink was named is told when it is
    /// (a launch opens its files before the loop exists), and `open` of a file that already
    /// has a tab is an open too. Undone, the sink heard neither.
    #[test]
    fn opens_before_the_sink_are_told_to_it_and_a_reopen_is_an_open() {
        use crate::workspace::NoteEvent;
        let dir = temp_dir("told");
        let path = write(&dir, "doc.md", "# Doc\n");
        let other = write(&dir, "other.md", "# Other\n");
        let mut ws = workspace();
        ws.open(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        ws.set_note_events(move |e| _ = tx.send(e));
        assert_eq!(rx.try_recv(), Ok(NoteEvent::Opened(path.clone())));
        assert!(rx.try_recv().is_err());
        ws.open(&other).unwrap();
        assert_eq!(rx.try_recv(), Ok(NoteEvent::Opened(other.clone())));
        // The first file again: its tab is shown, and that is an open.
        assert_eq!(ws.open(&path), Ok(0));
        assert_eq!(rx.try_recv(), Ok(NoteEvent::Opened(path.clone())));
        assert!(rx.try_recv().is_err());
        _ = std::fs::remove_dir_all(&dir);
    }
}
