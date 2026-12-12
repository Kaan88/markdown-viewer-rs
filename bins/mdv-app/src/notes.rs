//! The Notes face of the Files pane: mdedit's notes library in the viewer, written to only
//! through the shared writers (adding a file, and the Manual sort's drags; the open log is
//! the toolkit's `record_open`).
//!
//! The library is mdedit's: its folder is named by `library_dir` in mdedit's `settings.ini`,
//! found and read by [`mdshared_app::library::put`], and its rows are the shared
//! [`mdshared_app::library::tree`]. Nothing here reads the library at launch: the folder is
//! looked at once, on a helper thread once the window runs ([`find_library`]; is there one, so
//! the head offers the face), and read when the face is first shown, and again on Refresh or
//! after an add, with the sort (`library.ini`) and the times beside it. There is no timer and
//! no watcher.
//!
//! A build never reads the owner's library by accident (mdedit D-067): with no session (a shot,
//! `--no-session`) or with a scratch `MDVIEW_SETTINGS`, the library is found only through an
//! explicit `MDEDIT_SETTINGS` naming a scratch settings file of mdedit's.

use crate::chrome::{Ctx, glyph};
use crate::gfx::{Face, Painter, Rect, mix};
use crate::ui::{Hit, Scroller, Side, Ui};
use crate::workspace::Workspace;
use mdshared_app::files::FileStamp;
use mdshared_app::job::Job;
use mdshared_app::library::order::{self, Order, Sort};
use mdshared_app::library::put::{self, PutError};
use mdshared_app::library::times::Times;
use mdshared_app::library::tree::{self, Kind, Row};
use mdshared_app::library::{self, Library};
use mdshared_ui::anim::Animator;
use mdshared_ui::dnd;
use mdshared_ui::pane::{
    HEAD, HEAD_ACTION, ROW, ROW_H, Switch, draw_head, draw_head_switches, draw_row_fill,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Said when a note's file is not where the library says.
pub const MISSING: &str = "That note is not where the library says it is.";
pub const NO_FOLDER: &str = "No library folder yet";
pub const NO_NOTES: &str = "No notes yet";
pub const NO_LIBRARY: &str = "There is no notes library: mdedit's settings were not found.";
pub const NEEDS_FILE: &str = "Save this file first: the library keeps links to files.";

pub fn added(title: &str, group: &str) -> String {
    format!("\u{201c}{title}\u{201d} is in {group} now.")
}

pub fn already(title: &str) -> String {
    format!("\u{201c}{title}\u{201d} is already in the notes library.")
}

/// Why nothing was added to the library file `file`. The shared writer refuses a file that is
/// not UTF-8 text, rather than write its letters back changed, and one that changed on disk
/// between its read and the write: mdedit, which owns the library, may have saved it just then
/// (audit 4, E6 and D3).
pub fn not_added(file: &Path, why: &PutError) -> String {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match why {
        PutError::Changed => format!(
            "{name} changed on disk just then (mdedit may have saved it), so nothing was \
             written. Add the file again."
        ),
        PutError::NotUtf8 => format!(
            "{name} is not UTF-8 text, so nothing was written. Save it as UTF-8 in mdedit first."
        ),
        other => format!("The library file could not be written: {other}"),
    }
}

/// Why the reader's choice of sort could not be kept in `library.ini` (the folder may not be
/// writable), or why the file there was left as it is: one that is not the library apps' own
/// — someone else's file, or not UTF-8 text — is not replaced (the toolkit's F17), so the
/// sort cannot be kept in it. A refused choice changes nothing here either: the tick and
/// the rows stay in the sort the library was in ([`Notes::choose_sort`]).
pub fn sort_not_kept(dir: &Path, why: &std::io::Error) -> String {
    if why.kind() == std::io::ErrorKind::InvalidData {
        return format!(
            "The sort could not be kept: {} was not written by mdview or mdedit, so it was \
             left as it is.",
            order::FILE
        );
    }
    format!(
        "The sort could not be kept in {}: {why}",
        dir.join(order::FILE).display()
    )
}

/// Why an open was not written to the library's log of opens (`opened.ini`): the file there
/// is not the library apps' own, or the log could not be written. The open itself happened;
/// only the "Last opened" sort will not show it.
pub fn open_not_logged(why: &std::io::Error) -> String {
    if why.kind() == std::io::ErrorKind::InvalidData {
        return format!(
            "The open was not logged: {} was not written by mdview or mdedit, so it was \
             left as it is.",
            mdshared_app::library::times::OPENED_FILE
        );
    }
    format!("The open could not be logged: {why}")
}

/// A library file's name, for the words that say why a move wrote nothing.
fn name_of(file: &Path) -> String {
    file.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.display().to_string())
}

/// A library file's text as its writers take it: decoded, and whether it began with a UTF-8
/// byte order mark (kept for the write). A file that is not UTF-8 text (another code page, or
/// UTF-16) is refused, as adding a note refuses it: written back it would change every letter
/// outside ASCII.
///
/// The read is the toolkit's bounded one ([`library::read_text_bounded`]): a file over the
/// library's limit ([`library::MAX_FILE_BYTES`]) is refused and never read past it. The
/// stamp is the file's as the read found it: [`write_library_text`] takes it back and writes
/// only while it holds.
fn library_text(file: &Path) -> Result<LibraryText, String> {
    use mdshared_app::library::ReadTextError;
    let stamp = mdshared_app::files::stamp(file);
    let (text, bom) = library::read_text_bounded(file).map_err(|why| match why {
        ReadTextError::TooLarge => {
            format!("{} is too large for the library to read.", name_of(file))
        }
        ReadTextError::NotUtf8 => not_text(file),
        other => format!(
            "The library file {} could not be read: {other}",
            name_of(file)
        ),
    })?;
    // A save that landed during the read: the text may be half of it.
    if mdshared_app::files::stamp(file) != stamp {
        return Err(changed_under_you(file));
    }
    Ok(LibraryText { text, bom, stamp })
}

/// A library file as [`library_text`] read it.
#[derive(Debug)]
struct LibraryText {
    text: String,
    bom: bool,
    /// The file's stamp at the read: what a write of it is checked against.
    stamp: FileStamp,
}

fn check_library_text_size(file: &Path, text: &str, bom: bool) -> Result<(), String> {
    if text.len() + if bom { 3 } else { 0 } > library::MAX_FILE_BYTES {
        return Err(format!(
            "{} would be too large for the library to read.",
            name_of(file)
        ));
    }
    Ok(())
}

/// Writes a library file's new text, with the byte order mark it had, through
/// `files::replace`: a temporary name of its own beside the file, the file's permissions kept,
/// and nothing left behind when it fails. `read` is the file's stamp when the text this one
/// was made from was read: a file that is no longer that one (mdedit, or another program,
/// saved it in between) is not written over, and `changed` says so.
fn write_library_text(
    file: &Path,
    text: &str,
    bom: bool,
    read: FileStamp,
    changed: impl FnOnce() -> String,
) -> Result<(), String> {
    check_library_text_size(file, text, bom)?;
    #[cfg(test)]
    test_gates::before_write::run(file);
    if mdshared_app::files::stamp(file) != read {
        return Err(changed());
    }
    let mut bytes = Vec::with_capacity(text.len() + 3);
    if bom {
        bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    bytes.extend_from_slice(text.as_bytes());
    mdshared_app::files::replace(file, &bytes).map_err(|e| write_failed(file, &e))
}

/// Whether `line` of a library file's text is the note naming `path`.
fn note_at(text: &str, dir: &Path, line: usize, path: &Path) -> bool {
    library::parse(text, dir)
        .entries
        .iter()
        .any(|e| e.line == line && mdshared_app::paths::same_path(&e.path, path))
}

/// The original bytes of a line in decoded UTF-8, including any line ending.
fn source_line(text: &str, line: usize) -> Option<&str> {
    text.split_inclusive('\n').nth(line.checked_sub(1)?)
}

/// Checks that removal would take exactly one listed entry. At the parser's entry limit,
/// removing a line can expose a previously hidden entry and leave the count unchanged.
fn source_without_note(text: &str, dir: &Path, line: usize, path: &Path) -> Result<String, String> {
    let was = library::parse(text, dir);
    if !was
        .entries
        .iter()
        .any(|e| e.line == line && mdshared_app::paths::same_path(&e.path, path))
    {
        return Err("The original line changed on disk.".into());
    }
    let removed = library::remove_note(text, line)
        .ok_or_else(|| "The original line could not be removed.".to_string())?;
    if library::parse(&removed, dir).entries.len() + 1 != was.entries.len() {
        return Err("Removing the original line would change other entries.".into());
    }
    Ok(removed)
}

/// Rechecks the exact line and the note's path after the destination write. Apply the
/// removal to this fresh source text so unrelated edits survive the move.
fn remove_moved_note(
    file: &Path,
    dir: &Path,
    line: usize,
    path: &Path,
    original: &str,
) -> Result<(), String> {
    let LibraryText { text, bom, stamp } = library_text(file)?;
    if source_line(&text, line) != Some(original) {
        return Err("The original line changed on disk.".into());
    }
    let removed = source_without_note(&text, dir, line, path)?;
    write_library_text(file, &removed, bom, stamp, || {
        format!("{} changed on disk just then.", name_of(file))
    })
}

fn not_text(file: &Path) -> String {
    format!(
        "{} is not UTF-8 text. Save it as UTF-8 in mdedit first.",
        name_of(file)
    )
}

fn write_failed(file: &Path, why: &std::io::Error) -> String {
    format!(
        "The library file {} could not be written: {why}",
        name_of(file)
    )
}

fn changed_under_you(file: &Path) -> String {
    format!(
        "{} changed on disk just then (mdedit may have saved it), so nothing was moved. \
         Read the library again (Refresh) and drag it once more.",
        name_of(file)
    )
}

fn read_back(file: &Path) -> String {
    format!(
        "{} would not read back as its notes, so nothing was written.",
        name_of(file)
    )
}

/// A pane narrower than this leaves the notes' folders out: the titles need the room.
const FOLDER_MIN_PANE: f32 = 210.0;
const FOLDER_GAP: f32 = 10.0;

/// The settings file of mdedit that names the library, or `None` when this run must not look:
/// an explicit `MDEDIT_SETTINGS` always counts; otherwise a run with no session, or with a
/// scratch `MDVIEW_SETTINGS`, has no library, and a normal run uses mdedit's own file.
pub fn settings_file(
    explicit: Option<PathBuf>,
    session: Option<&Path>,
    scratch: bool,
    default: Option<PathBuf>,
) -> Option<PathBuf> {
    if explicit.is_some() {
        return explicit;
    }
    if session.is_none() || scratch {
        return None;
    }
    default
}

/// The settings file of mdedit's that names the library this run uses, for mdview's `session`
/// file: [`settings_file`] from the environment. Nothing on disk is read.
pub fn library_settings(session: Option<&Path>) -> Option<PathBuf> {
    settings_file(
        std::env::var_os("MDEDIT_SETTINGS").map(PathBuf::from),
        session,
        std::env::var_os("MDVIEW_SETTINGS").is_some(),
        mdshared_app::settings::default_settings_path("mdedit"),
    )
}

/// The library folder mdedit's settings file `settings` names, read from it.
pub fn library_dir(settings: Option<&Path>) -> Option<PathBuf> {
    put::dir_from_settings(settings?)
}

/// The library folder a run found, and whether it was there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub dir: Option<PathBuf>,
    pub available: bool,
}

/// Reads mdedit's settings file and looks at the library folder it names: what a window does
/// on a helper thread once it runs ([`Notes::found`] takes the answer), so a folder on a share
/// that does not answer holds no frame (audit 4, E12).
pub fn find_library(settings: Option<&Path>) -> Found {
    find_library_in(library_dir(settings))
}

/// [`find_library`] for the folder the settings named.
pub(crate) fn find_library_in(dir: Option<PathBuf>) -> Found {
    let available = dir.as_deref().is_some_and(Path::is_dir);
    Found { dir, available }
}

/// A file waiting for the reader's yes before it is written into a library file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub file: PathBuf,
    pub note: PathBuf,
    pub title: String,
    pub group: String,
}

/// What a press holds in the Manual sort: a note (the row it was taken on, its file as the
/// library lists it, its line in its group's file, that file) or a group header (the row and
/// the group's file). The toolkit's `dnd::Drag` carries it; [`Notes::apply_drop`] writes the
/// drop where it lands.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum Held {
    Note {
        row: usize,
        path: PathBuf,
        line: usize,
        file: PathBuf,
    },
    Group {
        row: usize,
        file: PathBuf,
    },
}

impl Held {
    /// The row the press was taken on.
    pub fn row(&self) -> usize {
        match self {
            Held::Note { row, .. } | Held::Group { row, .. } => *row,
        }
    }
}

pub struct Notes {
    pub dir: Option<PathBuf>,
    /// The library folder was there when last looked at: the head offers the face.
    pub available: bool,
    /// The face shown in the Files pane.
    pub on: bool,
    /// The library as read: the one files are added to and the groups are named by.
    library: Option<Library>,
    /// The library in the sort chosen for it ([`order::arranged`]): the one the rows and the
    /// palette list.
    arranged: Option<Library>,
    /// The sort and the groups' order of this library, from `library.ini` in its folder: as
    /// last read or written here, which is what a write of it is merged against.
    order: Order,
    /// When each note's file changed, was made and was last opened, taken with the library
    /// ([`Times::read`]): what the time sorts go by, and the age at a row's end. The read
    /// looks at every note's file, so it runs on a thread of its own ([`Self::start_times`])
    /// when the window can be woken; until it lands the rows keep the times known before (the
    /// first read: none, every sort stable on the written order).
    times: Times,
    /// The times being read on their thread (`job::Job`, one at a time: a newer read cancels
    /// an older, and only this job's result is ever taken). The work answers `None` when it
    /// was cut short.
    times_job: Option<Job<Option<(PathBuf, Times)>>>,
    /// A log write landed during the current scan. One more scan will cover the burst.
    times_refresh_queued: bool,
    #[cfg(test)]
    pub(crate) times_reads_started: usize,
    /// The window's wake, set once its loop runs: without one (a `--shot` render, a test)
    /// the times are read in line, where the read always was.
    times_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    pub rows: Vec<Row>,
    folded: HashSet<String>,
    pub pending: Option<Pending>,
    /// Raised by every change of what the face draws, for the region's signature.
    pub stamp: u64,
    /// Changes only when a row index or its available actions may mean something else.
    pub row_stamp: u64,
    /// The library's notes resolved as a tab holds a path, for the palette: made the first time
    /// the palette lists the library after a read ([`resolve_notes`](Self::resolve_notes)), so
    /// the palette asks the disk nothing as the reader types (audit 4, E5).
    keys: Option<HashMap<PathBuf, PathBuf>>,
    /// What the face says with no rows, as the folder was when the library was last read: the
    /// drawing asks the disk nothing (audit 4, E12).
    no_rows: &'static str,
}

/// A window that closes while the notes' times are read lets that read go: its thread is
/// asked to stop, and does at its next look, rather than finish a result nobody will take.
impl Drop for Notes {
    fn drop(&mut self) {
        if let Some(job) = self.times_job.take() {
            job.cancel();
        }
    }
}

impl Notes {
    /// The library in the folder `dir`, looked at now (a shot, a test). A window looks on a
    /// helper thread instead: [`Notes::new`] of `None`, then [`found`](Self::found).
    pub fn new(dir: Option<PathBuf>) -> Notes {
        let available = dir.as_deref().is_some_and(Path::is_dir);
        Notes {
            dir,
            available,
            on: false,
            library: None,
            arranged: None,
            order: Order::default(),
            times: Times::default(),
            times_job: None,
            times_refresh_queued: false,
            #[cfg(test)]
            times_reads_started: 0,
            times_wake: None,
            rows: Vec::new(),
            folded: HashSet::new(),
            pending: None,
            stamp: 0,
            row_stamp: 0,
            keys: None,
            no_rows: NO_FOLDER,
        }
    }

    /// The answer of [`find_library`], which a window asks on a helper thread as it starts: the
    /// folder, and whether the head offers the face.
    pub fn found(&mut self, found: Found) {
        if (self.dir.as_ref(), self.available) == (found.dir.as_ref(), found.available) {
            return;
        }
        self.dir = found.dir;
        self.available = found.available;
        self.library = None;
        self.arranged = None;
        self.order = Order::default();
        self.times = Times::default();
        self.times_refresh_queued = false;
        if let Some(job) = self.times_job.take() {
            job.cancel();
        }
        self.keys = None;
        self.rows.clear();
        self.row_stamp += 1;
        self.stamp += 1;
    }

    /// The head shows its two switches.
    pub fn has_switch(&self) -> bool {
        self.available || self.on
    }

    /// Shows the face (reading the library the first time) or the files.
    pub fn show(&mut self, on: bool) {
        let on = on && self.dir.is_some();
        if on && self.library.is_none() {
            self.load();
        }
        if self.on != on {
            self.on = on;
            self.row_stamp += 1;
            self.stamp += 1;
        }
    }

    /// Reads the library again: the library and the sort and the groups' order of it
    /// (`library.ini`), together, wherever the library is read (showing the face, Refresh,
    /// after an add). The notes' times are asked for beside it ([`Self::start_times`]): the
    /// rows are built from the times known before, and follow the new ones when they land
    /// ([`Self::take_times`]).
    pub fn load(&mut self) {
        self.available = self.dir.as_deref().is_some_and(Path::is_dir);
        self.library = self.dir.as_deref().map(library::read);
        let order = self.dir.as_deref().map(Order::read).unwrap_or_default();
        self.row_stamp += u64::from(self.order.sort != order.sort);
        self.order = order;
        self.start_times();
        self.rearrange();
        self.keys = None;
        // What `tree::empty_state` says, from the look just taken.
        self.no_rows = if self.available { NO_NOTES } else { NO_FOLDER };
        self.rebuild();
    }

    /// Tells the window how to be woken when the notes' times have been read on their thread.
    /// Without a wake (a `--shot` render, a test) the read is done in line, where it always
    /// was, and the face is drawn with its times at once.
    pub fn set_times_wake(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.times_wake = Some(Arc::new(wake));
    }

    /// Starts the read of the notes' times on a thread of their own — a look at every listed
    /// note's file, and the log of opens (42 ms with 312 notes in mdedit): never on the
    /// window's thread, where the first read of the face is on the launch path. A read still
    /// running is let go first, and only this newest read's result is ever taken. Without a
    /// wake, or when no thread can be made, the read is done here.
    fn start_times(&mut self) {
        self.times_refresh_queued = false;
        if let Some(job) = self.times_job.take() {
            job.cancel();
        }
        let Some(library) = self.library.clone() else {
            self.times = Times::default();
            return;
        };
        if library.groups.is_empty() {
            self.times = Times::default();
            return;
        }
        let Some(wake) = self.times_wake.clone() else {
            self.times = Times::read(&library);
            return;
        };
        let started = Job::start(
            move || wake(),
            move |cancel, _| {
                if cancel.cancelled() {
                    #[cfg(test)]
                    crate::notes::test_gates::work_ended(&library.dir, true);
                    return None;
                }
                #[cfg(test)]
                crate::notes::test_gates::hold_work(&library.dir);
                let times = Times::read(&library);
                #[cfg(test)]
                crate::notes::test_gates::work_ended(&library.dir, cancel.cancelled());
                (!cancel.cancelled()).then_some((library.dir.clone(), times))
            },
        );
        match started {
            Ok(job) => {
                self.times_job = Some(job);
                #[cfg(test)]
                {
                    self.times_reads_started += 1;
                }
            }
            // No thread to be had: the read is worth the wait it takes here.
            Err(_) => {
                if let Some(library) = self.library.as_ref() {
                    self.times = Times::read(library);
                }
            }
        }
    }

    /// Takes the notes' times read on their thread, once they are there (the window's wake).
    /// True when a result was taken and applied: the rows follow the new times and the ages
    /// at their ends are the new times'. A wake from a read that a newer one let go answers
    /// false, and so does one while the read still runs.
    pub fn take_times(&mut self) -> bool {
        let Some(job) = self.times_job.as_ref() else {
            return false;
        };
        let mut read = job.take();
        if read.is_none() {
            // The read was still running. One poll that cannot miss a result that lands
            // between the looks (the toolkit's F14): `Job::finished` takes the result and,
            // seeing the read stopped, looks once more before it gives up — where
            // `take()` then `running()` dropped a result that arrived just then, with no
            // wake left to come back for it.
            #[cfg(test)]
            crate::notes::test_gates::poll::run();
            match job.finished() {
                None => return false,
                Some(later) => read = later,
            }
        }
        self.times_job = None;
        let mut applied = false;
        if let Some(Some((dir, times))) = read
            && self
                .dir
                .as_deref()
                .is_some_and(|d| mdshared_app::paths::same_path(d, &dir))
        {
            self.times = times;
            self.rearrange();
            self.rebuild();
            applied = true;
        }
        if self.times_refresh_queued {
            // The snapshot already has useful ages and ordering. Keep it visible while
            // the follow-up scan picks up the newer log writes.
            applied |= self.refresh_logged_times();
        }
        applied
    }

    /// The library in the sort chosen for it: the one the rows and the palette list.
    fn rearrange(&mut self) {
        self.arranged = self
            .library
            .as_ref()
            .map(|l| order::arranged(l, &self.order, &self.times));
    }

    /// Resolves the library's notes for the palette, once per read of the library: one look at
    /// the disk per note, here, rather than one per note at every change of the palette's list.
    pub fn resolve_notes(&mut self) {
        if self.keys.is_some() {
            return;
        }
        let keys = self.library.as_ref().map(|l| {
            l.entries()
                .map(|(_, e)| (e.path.clone(), crate::workspace::resolve(&e.path)))
                .collect()
        });
        self.keys = keys;
    }

    /// The note at `path` resolved as a tab would hold it, as [`resolve_notes`] found it; the
    /// path itself before that.
    ///
    /// [`resolve_notes`]: Self::resolve_notes
    pub fn resolved(&self, path: &Path) -> PathBuf {
        (self.keys.as_ref())
            .and_then(|k| k.get(path))
            .cloned()
            .unwrap_or_else(|| path.to_path_buf())
    }

    fn rebuild(&mut self) {
        let rows = self
            .arranged
            .as_ref()
            .map(|l| tree::rows(l, &self.folded))
            .unwrap_or_default();
        if self.rows != rows {
            self.rows = rows;
            self.row_stamp += 1;
        }
        self.stamp += 1;
    }

    /// A click on row `i`: a group or a section folds. A note is the caller's to open.
    pub fn toggle(&mut self, i: usize) {
        let Some(row) = self.rows.get(i) else {
            return;
        };
        if matches!(row.kind, Kind::Group | Kind::Section) {
            let key = row.key.clone();
            if !self.folded.remove(&key) {
                self.folded.insert(key);
            }
            self.rebuild();
        }
    }

    pub fn is_folded(&self, key: &str) -> bool {
        self.folded.contains(key)
    }

    /// The library as last read: the one files are added to, and the one files are named by.
    pub fn library(&self) -> Option<&Library> {
        self.library.as_ref()
    }

    /// The library in the sort chosen for it: the one the rows list and the palette does.
    pub fn shown(&self) -> Option<&Library> {
        self.arranged.as_ref()
    }

    /// The sort chosen for this library.
    pub fn sort(&self) -> Sort {
        self.order.sort
    }

    /// How long ago the note at `path` last changed, as a row's right end shows it ("2 h"),
    /// from the times taken with the library: `None` when they do not know it (the file is
    /// gone, or was not listed at the read). The disk is not read.
    pub fn age(&self, path: &Path, now: std::time::SystemTime) -> Option<String> {
        self.times.age(path, now)
    }

    /// mdview wrote the note at `path` (a task box ticked): its times look at the file again,
    /// so the age at its row's end is what the file is now.
    pub fn saved(&mut self, path: &Path) {
        self.times.refresh(path);
        self.stamp += 1;
    }

    /// Read the times after the writer saves an open. A read already in flight gets
    /// one follow-up, even when several writes complete before it returns.
    pub fn logged_open(&mut self, dir: &Path) {
        if self
            .dir
            .as_deref()
            .is_some_and(|current| mdshared_app::paths::same_path(current, dir))
        {
            if self.times_job.is_some() {
                self.times_refresh_queued = true;
            } else {
                self.refresh_logged_times();
            }
        }
    }

    /// Starts the refresh, applying it here only when it could be read inline.
    fn refresh_logged_times(&mut self) -> bool {
        self.start_times();
        if self.times_job.is_some() {
            return false;
        }
        self.rearrange();
        self.rebuild();
        true
    }

    /// Whether a press on row `i` can become a drag: a note or a group header, in the Manual
    /// sort only. A section is the owner's structure and stands as written; in every other
    /// sort nothing is dragged.
    pub fn can_drag(&self, i: usize) -> bool {
        self.order.sort == Sort::Manual
            && matches!(
                self.rows.get(i).map(|r| &r.kind),
                Some(Kind::Note { .. } | Kind::Group)
            )
    }

    /// What a press on row `i` holds, when it can be dragged.
    pub fn held(&self, i: usize) -> Option<Held> {
        let row = self.rows.get(i)?;
        match &row.kind {
            Kind::Note { path, line, .. } => {
                let file = self.group_file_of(i)?;
                Some(Held::Note {
                    row: i,
                    path: path.clone(),
                    line: *line,
                    file,
                })
            }
            Kind::Group => {
                // The group row is remembered by its file (`tree::key_of` keeps the path).
                Some(Held::Group {
                    row: i,
                    file: PathBuf::from(&row.key),
                })
            }
            _ => None,
        }
    }

    /// The file of the nearest group row at or above row `i`: the group a note belongs to.
    fn group_file_of(&self, i: usize) -> Option<PathBuf> {
        self.rows[..=i]
            .iter()
            .rev()
            .find(|r| r.kind == Kind::Group)
            .map(|r| PathBuf::from(&r.key))
    }

    /// Applies the drop of `held` at `at` (the place the pointer left it at, a row boundary):
    /// the toolkit's writers rewrite the group files (nothing else in them moves a byte, and
    /// the notes themselves are never written), the group's place goes into `library.ini`, and
    /// the library is read again so the rows are the new order. `Err` says why in the viewer's
    /// words; a drop where the row already stands writes nothing and is `Ok`.
    pub fn apply_drop(&mut self, held: &Held, at: usize) -> Result<(), String> {
        let Some(library) = self.library.clone() else {
            return Ok(());
        };
        match held {
            Held::Group { file, .. } => self.move_group(&library, file, at),
            Held::Note { .. } => self.move_note(&library, held, at),
        }
    }

    /// The held group into the place between the rows: above the next group at or after `at`
    /// (`tree::group_drop`; the end when there is none), through `Order::move_group` and
    /// `Order::write`.
    fn move_group(&mut self, library: &Library, file: &Path, at: usize) -> Result<(), String> {
        let before = tree::group_drop(&self.rows, at)
            .and_then(|i| self.rows.get(i))
            .map(|r| PathBuf::from(&r.key));
        let mut order = self.order.clone();
        if !order.move_group(library, file, before.as_deref()) {
            return Ok(());
        }
        let Some(dir) = self.dir.clone() else {
            return Ok(());
        };
        // Only the groups' order is this window's change: a sort mdedit chose since the
        // library was read here stays in the file (`Order::write_merged`).
        order
            .write_merged(&dir, &self.order)
            .map_err(|e| sort_not_kept(&dir, &e))?;
        self.load();
        Ok(())
    }

    /// The held note into the place between the rows (`tree::note_drop` gives the group, the
    /// section and the note it goes above). In its own file that is one write; into another,
    /// the new place first and the old line second, so that whatever goes wrong the note is
    /// listed somewhere.
    fn move_note(&mut self, library: &Library, held: &Held, at: usize) -> Result<(), String> {
        let Held::Note {
            path, line, file, ..
        } = held
        else {
            return Ok(());
        };
        // Above the first group there is nowhere to drop.
        let Some(drop) = tree::note_drop(&self.rows, at) else {
            return Ok(());
        };
        // The group it goes into: the group row the drop names, remembered by its file.
        let Some(group_row) = self.rows.get(drop.group) else {
            return Ok(());
        };
        let to_file = PathBuf::from(&group_row.key);
        let dir = library.dir.clone();
        // The note the rows show on the line the drop goes above. The line is from the last
        // load: in the file as it is now, it must still be that note, or the drop would land
        // above another.
        let shown_before = drop.before.map(|before| {
            let shown = self.rows[drop.group + 1..]
                .iter()
                .take_while(|r| r.kind != Kind::Group)
                .find_map(|r| match &r.kind {
                    Kind::Note { path, line, .. } if *line == before => Some(path.clone()),
                    _ => None,
                });
            (before, shown)
        });
        let before_is_shown = |text: &str, dir: &Path| match &shown_before {
            None => true,
            Some((before, Some(shown))) => note_at(text, dir, *before, shown),
            Some((_, None)) => false,
        };
        if mdshared_app::paths::same_path(&to_file, file) {
            let LibraryText { text, bom, stamp } = library_text(file)?;
            // The line is checked where it stands, in the text just read, and so is the
            // note it is dropped above: the line number is from the last load.
            if !note_at(&text, &dir, *line, path) || !before_is_shown(&text, &dir) {
                return Err(changed_under_you(file));
            }
            let new = match drop.before {
                Some(before) => order::move_note_before(&text, *line, before),
                // The group's own notes end before the first section heading.
                None if drop.section.is_empty() => library::move_note_in_group(&text, *line),
                None => library::move_note(&text, *line, &drop.section),
            };
            let Some(new) = new else {
                // Already where it was dropped (before itself, or at a section's end).
                return Ok(());
            };
            let was = library::parse(&text, &dir);
            let now = library::parse(&new, &dir);
            if now.entries.len() != was.entries.len()
                || !now.entries.iter().any(|e| tree::same_note(&e.path, path))
            {
                return Err(read_back(file));
            }
            write_library_text(file, &new, bom, stamp, || changed_under_you(file))?;
            self.load();
            Ok(())
        } else {
            // The note as its own file has it on that line, so the move keeps the link as
            // it was written (the toolkit's F5): brackets, `%20`, a relative path out of
            // the folder, a backslash — none is rebuilt from the title and the path.
            let LibraryText {
                text: from_text,
                bom: from_bom,
                stamp: from_stamp,
            } = library_text(file)?;
            let Some(original) = source_line(&from_text, *line) else {
                return Err(changed_under_you(file));
            };
            source_without_note(&from_text, &dir, *line, path)
                .and_then(|removed| check_library_text_size(file, &removed, from_bom))
                .map_err(|why| {
                    format!(
                        "Could not remove the source line from {}, so nothing was moved. {why}",
                        name_of(file)
                    )
                })?;
            let Some(written) = library::written_note(&from_text, *line) else {
                return Err(changed_under_you(file));
            };
            // The new place first, then the old line goes, so that whatever
            // goes wrong the note is listed somewhere.
            let LibraryText {
                text: to_text,
                bom: to_bom,
                stamp: to_stamp,
            } = library_text(&to_file)?;
            if !before_is_shown(&to_text, &dir) {
                return Err(changed_under_you(&to_file));
            }
            let added = match drop.before {
                Some(before) => order::add_written_before(&to_text, before, &written),
                None => library::add_written_in_group(&to_text, &drop.section, &written),
            };
            let Some(added) = added else {
                return Err(read_back(&to_file));
            };
            let was = library::parse(&to_text, &dir);
            let now = library::parse(&added, &dir);
            let occurrences = |notes: &[library::Entry]| {
                notes
                    .iter()
                    .filter(|e| tree::same_note(&e.path, path))
                    .count()
            };
            if now.entries.len() != was.entries.len() + 1
                || occurrences(&now.entries) != occurrences(&was.entries) + 1
            {
                return Err(read_back(&to_file));
            }
            // The source is looked at once more before anything is written: one that
            // changed since its read would leave the note listed twice.
            #[cfg(test)]
            test_gates::before_write::run(file);
            if mdshared_app::files::stamp(file) != from_stamp {
                return Err(changed_under_you(file));
            }
            write_library_text(&to_file, &added, to_bom, to_stamp, || {
                changed_under_you(&to_file)
            })?;
            #[cfg(test)]
            test_gates::after_destination::run();
            let removed = remove_moved_note(file, &dir, *line, path, original);
            self.load();
            removed.map_err(|why| {
                format!(
                    "Added to {}. Could not remove the original from {}. {why}",
                    name_of(&to_file),
                    name_of(file)
                )
            })
        }
    }

    /// The reader picked `sort` for this library: it is set and written to `library.ini` in the
    /// library's folder, and the rows are built again. A refused write keeps the previous sort.
    pub fn choose_sort(&mut self, sort: Sort) -> Result<(), String> {
        if self.order.sort == sort {
            return Ok(());
        }
        let mut order = self.order.clone();
        order.sort = sort;
        // Only the sort is this window's change: a group order mdedit wrote since the
        // library was read here stays in the file, and what was written is the order from
        // now on (`Order::write_merged`, with the order last read or written).
        if let Some(dir) = self.dir.as_deref() {
            order = order
                .write_merged(dir, &self.order)
                .map_err(|e| sort_not_kept(dir, &e))?;
        }
        self.order = order;
        self.row_stamp += 1;
        self.rearrange();
        self.rebuild();
        Ok(())
    }

    /// The groups an added file can go in, by name and file; empty when the library has none
    /// yet (the file is then made, as mdedit makes it).
    pub fn targets(&self) -> Vec<(String, PathBuf)> {
        self.library
            .iter()
            .flat_map(|l| l.groups.iter().map(|g| (g.name.clone(), g.file.clone())))
            .collect()
    }

    /// The library file a first note goes in when the library has none.
    pub fn default_file(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(library::DEFAULT_FILE))
    }

    /// What the face says when there are no rows: whether the folder was there when the library
    /// was last read. It is drawn on every repaint, so it asks the disk nothing.
    pub fn empty(&self) -> Option<&'static str> {
        self.rows.is_empty().then_some(self.no_rows)
    }

    /// Writes `note` into the library file `file` and reads the library again. Gives the title
    /// and the group's name for the toast.
    pub fn put(&mut self, file: &Path, note: &Path) -> Result<(String, String), String> {
        let dir = self.dir.clone().ok_or_else(|| NO_LIBRARY.to_string())?;
        let title = put::put_note(file, &[], note, &dir).map_err(|e| not_added(file, &e))?;
        self.load();
        let group = self
            .library
            .as_ref()
            .and_then(|l| {
                l.groups
                    .iter()
                    .find(|g| mdshared_app::paths::same_path(&g.file, file))
            })
            .map(|g| g.name.clone())
            .unwrap_or_else(|| {
                file.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        Ok((title, group))
    }

    /// The title the library lists `note` under, from the library as last read.
    pub fn listed(&self, note: &Path) -> Option<String> {
        put::listed_as(self.library.as_ref()?, note)
    }

    /// Everything the Files region's pixels depend on here.
    pub fn sig(&self) -> (bool, bool, u64) {
        (self.on, self.available, self.stamp)
    }
}

/// The head of the Files pane: its title, or with a library to show the two switches.
pub fn draw_head_row(c: &mut Ctx, ui: &Ui, r: Rect, title: &str) {
    if !ui.notes.has_switch() {
        draw_head(c.p, c.pal, r, title);
        return;
    }
    let lit = usize::from(ui.notes.on);
    let faces = [(glyph::FOLDER, "Files"), (glyph::BOOKMARK, "Notes")];
    let switches: Vec<Switch> = faces
        .iter()
        .enumerate()
        .map(|(i, (icon, label))| Switch {
            icon,
            label,
            lit: i == lit,
            fill: c.fill_for(Hit::PaneFace(i), false, false),
        })
        .collect();
    let rects = draw_head_switches(c.p, c.pal, r, &switches);
    for (i, b) in rects.into_iter().enumerate() {
        c.hit(Hit::PaneFace(i), b);
    }
}

/// `text` as far as `room` allows, keeping its end (the end of a folder's name tells more).
fn elide_left(p: &mut Painter, size: f32, text: &str, room: f32) -> String {
    if p.measure(Face::Ui, size, text) <= room {
        return text.to_string();
    }
    for (at, _) in text.char_indices() {
        let tail = format!("\u{2026}{}", &text[at..]);
        if p.measure(Face::Ui, size, &tail) <= room {
            return tail;
        }
    }
    String::new()
}

/// The text at a row's right end, and the room it takes with its gap. For a note, how long ago
/// its file changed, greyed ("2 h"; mdview shows no group name per row, so the age takes the
/// note's right end, D-307) — and where there is no age (the note's file is gone) the folder it
/// is in, as before. For a group or a section, its home folder, as before. A pane narrower than
/// [`FOLDER_MIN_PANE`], or one where the title needs the room, leaves the text out.
fn row_side_text(
    p: &mut Painter,
    row: &Row,
    face: Face,
    pane: f32,
    room: f32,
    notes: &Notes,
    now: std::time::SystemTime,
) -> (String, f32) {
    if pane < FOLDER_MIN_PANE {
        return (String::new(), 0.0);
    }
    if let Kind::Note { path, .. } = &row.kind
        && let Some(age) = notes.age(path, now)
    {
        let title = p.measure(face, 12.5, &row.label);
        let spare = (room - title - FOLDER_GAP).max(room * 0.3 - FOLDER_GAP);
        if spare < 24.0 {
            return (String::new(), 0.0);
        }
        let w = p.measure(Face::Ui, 11.5, &age);
        return (age, w);
    }
    let folder = match &row.kind {
        Kind::Note { path, .. } => tree::folder_of(path),
        _ => row.home.clone(),
    };
    let Some(folder) = folder else {
        return (String::new(), 0.0);
    };
    let title = p.measure(face, 12.5, &row.label);
    let spare = (room - title - FOLDER_GAP).max(room * 0.3 - FOLDER_GAP);
    if spare < 24.0 {
        return (String::new(), 0.0);
    }
    let shown = elide_left(p, 11.5, &folder, spare);
    if shown.is_empty() {
        return (shown, 0.0);
    }
    let w = p.measure(Face::Ui, 11.5, &shown);
    (shown, w)
}

/// The Files pane showing the library: the rows, a note's folder dimmed at the right, a missing
/// note marked, the count of a folder too large to read whole, and Refresh in the head.
pub fn draw(c: &mut Ctx, anim: &mut Animator, ws: &Workspace, ui: &mut Ui, r: Rect) {
    let pal = *c.pal;
    draw_head_row(c, ui, r, "NOTES");
    // The sort button, left of Refresh, while the library folder is there to be sorted.
    if ui.notes.on && ui.notes.available {
        let b = Rect::new(r.right() - 2.0 * HEAD_ACTION, r.y + 6.0, 28.0, 28.0);
        if let Some(fill) = c.fill_for(Hit::NotesSort, false, false) {
            c.p.rbox(b, 5.0, fill);
        }
        c.p.icon(glyph::SORT, 14.0, b.cx(), b.cy(), pal.muted);
        c.hit(Hit::NotesSort, b);
    }
    let b = Rect::new(r.right() - HEAD_ACTION, r.y + 6.0, 28.0, 28.0);
    if let Some(fill) = c.fill_for(Hit::NotesRefresh, false, false) {
        c.p.rbox(b, 5.0, fill);
    }
    c.p.icon(glyph::RELOAD, 14.0, b.cx(), b.cy(), pal.muted);
    c.hit(Hit::NotesRefresh, b);

    let mut area = Rect::new(r.x, r.y + HEAD, r.w, (r.h - HEAD).max(0.0));
    let omitted = ui.notes.shown().and_then(|l| {
        let shown = ui
            .notes
            .rows
            .iter()
            .filter(|r| r.kind == Kind::Group)
            .count();
        tree::omitted_label(shown, l.groups.len(), l.omitted)
    });
    let foot = omitted.as_ref().map(|_| {
        area.h = (area.h - ROW_H).max(0.0);
        Rect::new(r.x, r.bottom() - ROW_H, r.w, ROW_H)
    });
    let panes = &mut ui.panes;
    panes.files_content = ui.notes.rows.len() as f32 * ROW + 8.0;
    panes.files_view = area.h;
    panes.files_scroll = panes
        .files_scroll
        .clamp(0.0, (panes.files_content - area.h).max(0.0));
    let scroll = panes.files_scroll;
    if let Some(text) = ui.notes.empty() {
        let cy = area.y + 40.0;
        c.p.text_center(
            Face::Ui,
            13.0,
            Rect::new(r.x + 8.0, cy - 10.0, r.w - 16.0, 20.0),
            text,
            pal.muted,
        );
    }
    let active = ws.active_tab().map(|t| t.path().to_path_buf());
    let quiet = mix(pal.text, pal.muted, 0.35);
    // The ages at the rows' ends are one "now" for the frame, asked of the times taken with the
    // library: the disk is read once per read of the library, never per frame.
    let now = std::time::SystemTime::now();
    let old = c.p.clip(area);
    let first = (scroll / ROW).floor() as usize;
    for (i, row) in ui.notes.rows.iter().enumerate().skip(first) {
        let y = area.y + i as f32 * ROW - scroll;
        if y > area.bottom() {
            break;
        }
        let rr = Rect::new(r.x + 6.0, y, r.w - 12.0, ROW_H);
        let hit = Hit::NotesRow(i);
        let selected = match &row.kind {
            Kind::Note { path, .. } => active.as_deref().is_some_and(|a| tree::same_note(a, path)),
            _ => false,
        };
        draw_row_fill(
            c.p,
            &pal,
            rr,
            c.hover == Some(hit),
            c.pressed == Some(hit),
            selected,
        );
        let ix = r.x + 14.0 + (row.depth as f32 + 1.0) * 14.0;
        let cy = rr.cy();
        let (face, color) = match &row.kind {
            Kind::Group | Kind::Section => {
                let open = !ui.notes.is_folded(&row.key);
                let id = crate::motion::notes_fold(&row.key);
                let motion = crate::motion::DISCLOSURE;
                glyph::draw_disclosure_animated_with(
                    c.p,
                    anim,
                    id,
                    ix - 8.0,
                    cy,
                    8.0,
                    open,
                    pal.faint,
                    motion,
                );
                if row.kind == Kind::Group {
                    c.p.icon(glyph::BOOKMARK, 13.0, ix + 9.0, cy, pal.folder);
                    (Face::Semibold, pal.text)
                } else {
                    (Face::Semibold, mix(pal.text, pal.muted, 0.15))
                }
            }
            Kind::Note { missing, .. } => {
                let icon = if *missing { glyph::WARN } else { glyph::DOC };
                let tint = if selected { pal.accent } else { pal.muted };
                c.p.icon(icon, 13.0, ix + 9.0, cy, tint);
                let color = if selected {
                    pal.text
                } else if *missing {
                    pal.muted
                } else {
                    quiet
                };
                (Face::Ui, color)
            }
            Kind::Editing => continue,
        };
        let x = if row.kind == Kind::Section {
            ix + 4.0
        } else {
            ix + 23.0
        };
        c.hit(hit, rr);
        let right = rr.right() - 12.0;
        let mut max = (right - x).max(0.0);
        let (shown, w) = row_side_text(c.p, row, face, r.w, max, &ui.notes, now);
        if w > 0.0 {
            c.p.text_right(Face::Ui, 11.5, right, cy, &shown, pal.faint);
            max = (max - w - FOLDER_GAP).max(0.0);
        }
        c.p.text(face, 12.5, x, cy, &row.label, color, max);
    }
    // The manual drag: the line where the drop would land, and the held row following the
    // pointer — faded over a place, fainter away from every one (the toolkit's model keeps
    // both). Both stay inside the pane, where the drop can land.
    let (image, place) = (ui.notes_drag.image(), ui.notes_drag.target().copied());
    if let (Some(image), Some(place)) = (image, place) {
        let at = place.index().min(ui.notes.rows.len());
        let y = area.y + at as f32 * ROW - scroll;
        c.p.fill(
            Rect::new(
                r.x + 6.0,
                y - dnd::place::LINE / 2.0,
                r.w - 12.0,
                dnd::place::LINE,
            ),
            pal.accent,
        );
        let row = ui
            .notes_drag
            .source()
            .and_then(|held| ui.notes.rows.get(held.row()));
        if let Some(row) = row {
            let under = dnd::begin_image(c.p, &image);
            draw_row_fill(c.p, &pal, image.rect, false, false, false);
            let cy = image.rect.cy();
            let ix = image.rect.x + 8.0 + (row.depth as f32 + 1.0) * 14.0;
            let right = (image.rect.right() - ix - 35.0).max(0.0);
            match &row.kind {
                Kind::Group => {
                    c.p.icon(glyph::BOOKMARK, 13.0, ix + 9.0, cy, pal.folder);
                    c.p.text(
                        Face::Semibold,
                        12.5,
                        ix + 23.0,
                        cy,
                        &row.label,
                        pal.text,
                        right,
                    );
                }
                Kind::Note { missing, .. } => {
                    let icon = if *missing { glyph::WARN } else { glyph::DOC };
                    c.p.icon(icon, 13.0, ix + 9.0, cy, pal.muted);
                    c.p.text(Face::Ui, 12.5, ix + 23.0, cy, &row.label, quiet, right);
                }
                _ => {}
            }
            dnd::end_image(c.p, &under, &image);
        }
    }
    c.p.restore(old);
    let thumb_hit = Hit::ScrollBar(Scroller::Pane(Side::Files));
    if let Some((track, thumb)) =
        crate::panes::scrollbar(area, ui.panes.files_content, area.h, scroll)
    {
        let active = c.hover == Some(thumb_hit)
            || matches!(
                ui.drag,
                Some(crate::ui::Drag::Bar(Scroller::Pane(Side::Files)))
            );
        crate::panes::draw_scrollbar(c.p, &pal, track, thumb, active);
        c.hit(thumb_hit, track);
    }
    crate::panes::edge(c, r, Side::Files, false);
    if let (Some(foot), Some(label)) = (foot, omitted) {
        c.p.fill(Rect::new(foot.x, foot.y, foot.w, c.p.px()), pal.popup_line);
        c.p.text(
            Face::Ui,
            12.0,
            r.x + 14.0,
            foot.y + 8.0,
            &label,
            pal.muted,
            (foot.w - 28.0).max(0.0),
        );
    }
}

/// The two gates the test of the poll's race ([`Notes::take_times`]) holds the times read
/// with: one in the read's work, armed for one library folder, and one between the poll's
/// looks, set on the thread that polls. Every other test passes both untouched, and no
/// gate exists outside a test build.
#[cfg(test)]
pub(crate) mod test_gates {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// The read's work waits here while a test arms it for its library folder.
    static WORK: Mutex<Option<(PathBuf, Receiver<()>)>> = Mutex::new(None);

    /// Arms the work gate for `dir`; the returned sender opens it (sending or dropping).
    pub(crate) fn arm_work(dir: &Path) -> Sender<()> {
        let (tx, rx) = channel();
        *WORK.lock().unwrap() = Some((dir.to_path_buf(), rx));
        tx
    }

    /// The work's side: wait at the gate armed for this read's folder (taken, so it is
    /// one-shot), at most two seconds, so a broken test fails instead of holding the read
    /// for ever.
    pub(crate) fn hold_work(dir: &Path) {
        let mut guard = WORK.lock().unwrap();
        if guard.as_ref().is_some_and(|(armed, _)| *armed == dir) {
            let (_, rx) = guard.take().expect("just looked at it");
            drop(guard);
            let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
        }
    }

    /// How each read's work ended, by its library folder: whether it had been cancelled.
    static ENDED: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());

    pub(crate) fn work_ended(dir: &Path, cancelled: bool) {
        ENDED.lock().unwrap().push((dir.to_path_buf(), cancelled));
    }

    /// Whether the read of `dir`'s times ended cancelled; `None` while none has ended.
    pub(crate) fn work_ended_cancelled(dir: &Path) -> Option<bool> {
        let ended = ENDED.lock().unwrap();
        ended.iter().find(|(d, _)| d == dir).map(|(_, c)| *c)
    }

    /// The poll's gate between its looks, as the toolkit's own F14 hook is: set on the
    /// thread that polls, run once.
    pub(crate) mod poll {
        use std::cell::RefCell;
        thread_local! {
            static BETWEEN: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
        }

        /// Arms the gate: the next poll on this thread runs `f` (once) between its looks.
        pub(crate) fn set(f: impl FnOnce() + 'static) {
            BETWEEN.with(|b| *b.borrow_mut() = Some(Box::new(f)));
        }

        pub(crate) fn run() {
            if let Some(f) = BETWEEN.with(|b| b.borrow_mut().take()) {
                f();
            }
        }
    }

    /// Runs just before a library file's stamp is checked for its write, with the file: a
    /// test saves the file there, as mdedit would between the pane's read and its write.
    pub(crate) mod before_write {
        use std::cell::RefCell;
        use std::path::Path;

        type Edit = Box<dyn FnMut(&Path)>;
        thread_local! {
            static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
        }

        pub(crate) fn set(f: impl FnMut(&Path) + 'static) {
            EDIT.with(|edit| *edit.borrow_mut() = Some(Box::new(f)));
        }

        pub(crate) fn run(file: &Path) {
            let taken = EDIT.with(|edit| edit.borrow_mut().take());
            if let Some(mut f) = taken {
                f(file);
                EDIT.with(|edit| *edit.borrow_mut() = Some(f));
            }
        }
    }

    pub(crate) mod after_destination {
        use std::cell::RefCell;

        thread_local! {
            static EDIT: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
        }

        pub(crate) fn set(f: impl FnOnce() + 'static) {
            EDIT.with(|edit| *edit.borrow_mut() = Some(Box::new(f)));
        }

        pub(crate) fn run() {
            if let Some(f) = EDIT.with(|edit| edit.borrow_mut().take()) {
                f();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mdview-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn library_at(dir: &Path) {
        std::fs::create_dir_all(dir.join("Personal")).unwrap();
        std::fs::write(dir.join("Personal/Budget.md"), "# Budget\n").unwrap();
        std::fs::write(
            dir.join("Personal.md"),
            "# Personal\n\n## Money\n\n- [Budget](<Personal/Budget.md>)\n- [Gone](<Personal/Gone.md>)\n",
        )
        .unwrap();
    }

    #[test]
    fn a_run_without_a_session_or_with_a_scratch_one_finds_no_library_unless_told_to() {
        let mdedit = Some(PathBuf::from("D:/scratch/settings.ini"));
        let own = Some(PathBuf::from("C:/real/settings.ini"));
        let session = Path::new("C:/mdview/settings.ini");
        // An explicit settings file of mdedit's always counts.
        assert_eq!(
            settings_file(mdedit.clone(), None, false, own.clone()),
            mdedit
        );
        // No session (a shot, --no-session): nothing of the owner's is read.
        assert_eq!(settings_file(None, None, false, own.clone()), None);
        // A scratch MDVIEW_SETTINGS is no licence to read mdedit's real file.
        assert_eq!(settings_file(None, Some(session), true, own.clone()), None);
        // A normal run uses mdedit's own file.
        assert_eq!(settings_file(None, Some(session), false, own.clone()), own);
    }

    #[test]
    fn the_face_lists_the_library_folds_and_marks_what_is_missing() {
        let s = scratch("rows");
        let lib = s.join("library");
        library_at(&lib);
        let mut n = Notes::new(Some(lib.clone()));
        assert!(n.available && n.has_switch());
        assert!(n.rows.is_empty(), "nothing is read until the face shows");
        n.show(true);
        let labels: Vec<_> = n.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["Personal", "Money", "Budget", "Gone"]);
        assert!(matches!(n.rows[3].kind, Kind::Note { missing: true, .. }));
        n.toggle(1);
        assert_eq!(n.rows.len(), 2, "folding Money hides its notes");
        n.toggle(2);
        assert_eq!(n.rows.len(), 2, "a note does not fold");
        n.toggle(1);
        assert_eq!(n.rows.len(), 4);
    }

    #[test]
    fn a_missing_folder_is_not_offered_and_says_so_when_shown() {
        let s = scratch("none");
        let n = Notes::new(Some(s.join("nowhere")));
        assert!(!n.has_switch());
        let mut n = n;
        n.show(true);
        assert_eq!(n.empty(), Some(NO_FOLDER));
        let mut none = Notes::new(None);
        none.show(true);
        assert!(!none.on, "no library, no face");
        std::fs::create_dir_all(s.join("empty")).unwrap();
        let mut e = Notes::new(Some(s.join("empty")));
        e.show(true);
        assert_eq!(e.empty(), Some(NO_NOTES));
    }

    #[test]
    fn adding_a_file_lists_it_and_a_second_add_finds_it_listed() {
        let s = scratch("put");
        let lib = s.join("library");
        library_at(&lib);
        let note = s.join("Plan.md");
        std::fs::write(&note, "# Plan\n").unwrap();
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        assert_eq!(n.listed(&note), None);
        let (_, file) = n.targets().remove(0);
        let (title, group) = n.put(&file, &note).unwrap();
        assert_eq!((title.as_str(), group.as_str()), ("Plan", "Personal"));
        assert_eq!(n.listed(&note).as_deref(), Some("Plan"));
        assert!(n.rows.iter().any(|r| r.label == "Plan"));
    }

    /// Audit 4, E6: the shared writer's refusals are said in the viewer's words, naming the
    /// library file: one that changed on disk between the read and the write (mdedit may have
    /// saved it just then) and one that is not UTF-8 text. Nothing was written in either case.
    #[test]
    fn a_refused_write_says_why_and_names_the_library_file() {
        let file = Path::new("library").join("Personal.md");
        assert_eq!(
            not_added(&file, &PutError::Changed),
            "Personal.md changed on disk just then (mdedit may have saved it), so nothing was \
             written. Add the file again."
        );
        assert_eq!(
            not_added(&file, &PutError::NotUtf8),
            "Personal.md is not UTF-8 text, so nothing was written. Save it as UTF-8 in mdedit first."
        );
        assert_eq!(
            not_added(&file, &PutError::Io("denied".into())),
            "The library file could not be written: denied"
        );
    }

    /// Release review 2: a library file over the limit is refused from its length, before
    /// it is read whole and decoded. Undone (`std::fs::read`, the size checked at the write)
    /// the oversized file reads as text.
    #[test]
    fn a_library_file_over_the_limit_is_refused_and_never_read_past_it() {
        let s = scratch("bounded");
        let file = s.join("Big.md");
        std::fs::write(&file, vec![b'x'; library::MAX_FILE_BYTES + 1]).unwrap();
        let why = library_text(&file).expect_err("refused");
        assert_eq!(why, "Big.md is too large for the library to read.");
        std::fs::write(&file, vec![b'x'; library::MAX_FILE_BYTES]).unwrap();
        let read = library_text(&file).expect("at the limit it is read");
        assert_eq!(read.text.len(), library::MAX_FILE_BYTES);
        assert_eq!(read.stamp, mdshared_app::files::stamp(&file));
        // What is not UTF-8 text and what is not there are said in the pane's words.
        std::fs::write(&file, [0xFF, 0xFE, b'x', 0]).unwrap();
        assert_eq!(
            library_text(&file).expect_err("UTF-16"),
            "Big.md is not UTF-8 text. Save it as UTF-8 in mdedit first."
        );
        std::fs::remove_file(&file).unwrap();
        let gone = library_text(&file).expect_err("gone");
        assert!(
            gone.starts_with("The library file Big.md could not be read: "),
            "{gone}"
        );
    }

    #[test]
    fn a_library_with_no_file_gets_notes_md_from_the_first_add() {
        let s = scratch("first");
        let lib = s.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        let note = s.join("Plan.md");
        std::fs::write(&note, "# Plan\n").unwrap();
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        assert!(n.targets().is_empty());
        let file = n.default_file().unwrap();
        n.put(&file, &note).unwrap();
        assert!(lib.join("notes.md").is_file());
        assert!(n.rows.iter().any(|r| r.label == "Plan"));
    }

    /// A library whose file names sort apart from the groups' names, so the manual and name
    /// orders differ: `aaa.md` is named Zeta, `zzz.md` Alpha group.
    fn two_groups(lib: &Path) {
        std::fs::write(
            lib.join("aaa.md"),
            "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n",
        )
        .unwrap();
        std::fs::write(
            lib.join("zzz.md"),
            "# Alpha group\n\n- [Mu note](<m/Mu.md>)\n",
        )
        .unwrap();
        std::fs::create_dir_all(lib.join("a")).unwrap();
        std::fs::write(lib.join("a/Beta.md"), "# Beta\n").unwrap();
        std::fs::write(lib.join("a/Alpha.md"), "# Alpha\n").unwrap();
        std::fs::create_dir_all(lib.join("m")).unwrap();
        std::fs::write(lib.join("m/Mu.md"), "# Mu\n").unwrap();
    }

    /// The sort is the library's own, kept in `library.ini` beside its group files: read with
    /// the library, and a choice is written there (so mdedit and the next read see it).
    #[test]
    fn the_sort_is_read_from_library_ini_and_a_choice_keeps_it_there() {
        let s = scratch("sort-ini");
        let lib = s.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        two_groups(&lib);
        // No file yet: the manual sort, as every library read before this had.
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        assert_eq!(n.sort(), Sort::Manual);
        // A sort written by mdedit (or another mdview) is taken.
        std::fs::write(lib.join("library.ini"), "[library]\nsort=name\n").unwrap();
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        assert_eq!(n.sort(), Sort::Name);
        // The reader picks another: it is written where the library keeps it.
        n.choose_sort(Sort::Changed).unwrap();
        let ini = std::fs::read_to_string(lib.join("library.ini")).unwrap();
        assert!(ini.contains("sort=changed"), "{ini}");
        assert_eq!(n.sort(), Sort::Changed);
    }

    /// A choice of sort writes only the sort: a group order another program wrote to
    /// `library.ini` since the library was read here is kept, and is this window's from
    /// then on. Undone (`Order::write`), the file lost its `group=` lines.
    #[test]
    fn a_choice_of_sort_keeps_a_group_order_written_since_the_read() {
        let s = scratch("sort-merged");
        let lib = s.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        two_groups(&lib);
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        std::fs::write(
            lib.join("library.ini"),
            "[library]\nsort=manual\ngroup=zzz.md\ngroup=aaa.md\n",
        )
        .unwrap();
        n.choose_sort(Sort::Changed).unwrap();
        assert_eq!(
            std::fs::read_to_string(lib.join("library.ini")).unwrap(),
            "[library]\nsort=changed\ngroup=zzz.md\ngroup=aaa.md\n"
        );
        // Back to Manual: the groups stand in the order that was kept.
        n.choose_sort(Sort::Manual).unwrap();
        let groups: Vec<&str> = (n.rows.iter())
            .filter(|r| r.kind == Kind::Group)
            .map(|r| r.label.as_str())
            .collect();
        assert_eq!(groups, ["Alpha group", "Zeta"]);
    }

    /// The rows follow the sort chosen: by the groups' and notes' names, or as written. A time
    /// sort with no times keeps the written order (every sort is stable on it).
    #[test]
    fn the_rows_follow_the_sort_chosen() {
        let s = scratch("sort-rows");
        let lib = s.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        two_groups(&lib);
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        fn labels(n: &Notes) -> Vec<&str> {
            n.rows.iter().map(|r| r.label.as_str()).collect()
        }
        // Manual: the files in name order, the notes as written.
        assert_eq!(
            labels(&n),
            ["Zeta", "Beta note", "Alpha note", "Alpha group", "Mu note"]
        );
        // Name: the groups by name, the notes by title.
        n.choose_sort(Sort::Name).unwrap();
        assert_eq!(
            labels(&n),
            ["Alpha group", "Mu note", "Zeta", "Alpha note", "Beta note"]
        );
        // A time sort with no times (the files were never looked at here): nothing moves.
        n.choose_sort(Sort::Opened).unwrap();
        assert_eq!(
            labels(&n),
            ["Zeta", "Beta note", "Alpha note", "Alpha group", "Mu note"]
        );
        // Back to the written order.
        n.choose_sort(Sort::Manual).unwrap();
        assert_eq!(
            labels(&n),
            ["Zeta", "Beta note", "Alpha note", "Alpha group", "Mu note"]
        );
    }

    /// The age at a note's row's end is how long ago its file changed; a note whose file is
    /// gone has none. mdview shows no group name per row (the note's folder is there instead),
    /// so the age takes the row's right end, and the folder returns where there is no age.
    #[test]
    fn an_age_is_what_the_file_was_at_the_read_and_a_saved_note_is_looked_at_again() {
        let s = scratch("age");
        let lib = s.join("library");
        library_at(&lib);
        let budget = lib.join("Personal/Budget.md");
        let now = std::time::SystemTime::now();
        // Budget was written 40 days ago: "1 mo" at the row's end.
        let older = now - std::time::Duration::from_secs(40 * 24 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&budget)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(older))
            .unwrap();
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        assert_eq!(n.age(&budget, now), Some("1 mo".to_string()));
        assert_eq!(n.age(&lib.join("Personal/Gone.md"), now), None);
        // mdview writes the note (a task box ticked): the age is what the file is now.
        std::fs::File::options()
            .write(true)
            .open(&budget)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(now))
            .unwrap();
        n.saved(&budget);
        assert_eq!(n.age(&budget, now), Some("now".to_string()));
        // A file mdview never wrote is left alone by `saved`.
        n.saved(&lib.join("Personal/Gone.md"));
        assert_eq!(n.age(&lib.join("Personal/Gone.md"), now), None);
    }

    /// The times that arrive under a held row are one thing; here, the read that a newer read
    /// let go never applies, whatever its wake says: only the newest read's result is ever
    /// taken, so the times are the newest read's.
    #[test]
    fn an_older_read_of_the_times_is_never_applied_after_a_newer() {
        use std::sync::mpsc::channel;
        let s = scratch("times-stale");
        let lib = s.join("library");
        library_at(&lib);
        let budget = lib.join("Personal/Budget.md");
        let (tx, rx) = channel();
        let mut n = Notes::new(Some(lib.clone()));
        n.set_times_wake(move || _ = tx.send(()));
        let now = std::time::SystemTime::now();
        n.show(true);
        // The first read has its result by now (two notes are read in a moment); it is left
        // untaken. Budget made forty days ago, and a newer read asked for.
        std::thread::sleep(std::time::Duration::from_millis(150));
        std::fs::File::options()
            .write(true)
            .open(&budget)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(now - std::time::Duration::from_secs(40 * 24 * 3600)),
            )
            .unwrap();
        n.load();
        // The older read's wake and the newer one arrive in some order: whichever it is, what
        // is applied is the newer read's times.
        let mut applied = false;
        for _ in 0..3 {
            if rx.recv_timeout(std::time::Duration::from_secs(10)).is_err() {
                break;
            }
            applied |= n.take_times();
            if applied {
                break;
            }
        }
        assert!(applied, "the newer read landed");
        assert_eq!(
            n.age(&budget, now),
            Some("1 mo".to_string()),
            "not the older read's times"
        );
    }

    /// The time sorts go by the times taken with the library: the notes and the groups newest
    /// first, and what has no such time after what has.
    #[test]
    fn the_time_sorts_go_by_the_times_taken_with_the_library() {
        let s = scratch("sort-times");
        let lib = s.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(
            lib.join("aaa.md"),
            "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n",
        )
        .unwrap();
        std::fs::write(lib.join("zzz.md"), "# Kappa\n\n- [Mu note](<m/Mu.md>)\n").unwrap();
        std::fs::create_dir_all(lib.join("a")).unwrap();
        std::fs::write(lib.join("a/Beta.md"), "# Beta\n").unwrap();
        std::fs::write(lib.join("a/Alpha.md"), "# Alpha\n").unwrap();
        std::fs::create_dir_all(lib.join("m")).unwrap();
        std::fs::write(lib.join("m/Mu.md"), "# Mu\n").unwrap();
        // Alpha changed a day ago, Beta an hour ago, Mu just now: in Last changed, Kappa's
        // group first (its note is the newest of any group), then Beta, then Alpha last.
        let now = std::time::SystemTime::now();
        let set = |path: &Path, ago: u64| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new()
                        .set_modified(now - std::time::Duration::from_secs(ago)),
                )
                .unwrap();
        };
        set(&lib.join("a/Alpha.md"), 24 * 3600);
        set(&lib.join("a/Beta.md"), 3600);
        set(&lib.join("m/Mu.md"), 60);
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        fn labels(n: &Notes) -> Vec<&str> {
            n.rows.iter().map(|r| r.label.as_str()).collect()
        }
        n.choose_sort(Sort::Changed).unwrap();
        assert_eq!(
            labels(&n),
            ["Kappa", "Mu note", "Zeta", "Beta note", "Alpha note"]
        );
        // A note whose file is gone has no time: after the ones that have one.
        std::fs::remove_file(lib.join("m/Mu.md")).unwrap();
        n.load();
        n.choose_sort(Sort::Changed).unwrap();
        assert_eq!(
            labels(&n),
            ["Zeta", "Beta note", "Alpha note", "Kappa", "Mu note"]
        );
    }

    /// A `library.ini` that is not the library apps' own is left as it is: the sort is
    /// refused with mdview's words (the toolkit's refusal is an `io::Error` whose kind is
    /// `InvalidData`; F17), and the file's bytes are what they were. The read of a foreign
    /// file is as none, so the face keeps the manual sort. With the words undone (the
    /// refusal shown through the toolkit's text) the message is not mdview's.
    #[test]
    fn a_foreign_library_ini_is_left_as_it_is_and_the_refusal_is_said() {
        let s = scratch("sort-foreign");
        let lib = s.join("library");
        std::fs::create_dir_all(&lib).unwrap();
        two_groups(&lib);
        let foreign = "[not the library's]\nkeeper=1\n";
        std::fs::write(lib.join("library.ini"), foreign).unwrap();
        let mut n = Notes::new(Some(lib.clone()));
        n.show(true);
        assert_eq!(n.sort(), Sort::Manual, "a foreign file reads as none");
        let why = n.choose_sort(Sort::Name).unwrap_err();
        assert_eq!(
            why,
            "The sort could not be kept: library.ini was not written by mdview or mdedit, \
             so it was left as it is."
        );
        assert_eq!(
            std::fs::read_to_string(lib.join("library.ini")).unwrap(),
            foreign,
            "not replaced"
        );
    }

    /// A `Notes` dropped while its times are read (the window closed) cancels that read.
    /// Undone — no `Drop` — the read's work ends not cancelled.
    #[test]
    fn dropping_the_notes_cancels_the_read_of_the_times() {
        use std::sync::mpsc::channel;
        let s = scratch("times-drop");
        let lib = s.join("library");
        library_at(&lib);
        let (tx, rx) = channel();
        let mut n = Notes::new(Some(lib.clone()));
        n.set_times_wake(move || _ = tx.send(()));
        let open_work = crate::notes::test_gates::arm_work(&lib);
        n.show(true);
        assert_eq!(n.times_reads_started, 1, "the read is on its thread");
        drop(n);
        drop(open_work);
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the read ended");
        assert_eq!(
            crate::notes::test_gates::work_ended_cancelled(&lib),
            Some(true)
        );
    }

    /// A result that lands between the poll's looks is not dropped (the toolkit's F14). The
    /// test holds the read's work, walks the poll between its looks, ends the read there,
    /// and holds the job's last wake before it clears the running flag: the wake has fired
    /// (so no other is coming) and the flag is still up. The old `take()` then `running()`
    /// gave up there and the times never landed; `Job::finished` looks once more and takes
    /// them. With the fix undone — `take()` then `running()`, the poll's gate kept — the
    /// poll answers false and the assertion fails.
    #[test]
    fn a_result_that_lands_between_the_polls_looks_is_not_dropped() {
        use std::sync::Mutex;
        use std::sync::mpsc::channel;
        const WAIT: std::time::Duration = std::time::Duration::from_secs(10);
        let s = scratch("times-race");
        let lib = s.join("library");
        library_at(&lib);
        let budget = lib.join("Personal/Budget.md");
        let now = std::time::SystemTime::now();
        // Budget written forty days ago, so the applied times are told from the empty ones.
        std::fs::File::options()
            .write(true)
            .open(&budget)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(now - std::time::Duration::from_secs(40 * 24 * 3600)),
            )
            .unwrap();
        // The job's last wake signals the test and then holds: it fires after the result is
        // in place and before the running flag goes down.
        let (wake_at, wake_at_rx) = channel::<()>();
        let (open_wake, wake_holds) = channel::<()>();
        let wake = {
            let at = Mutex::new(wake_at);
            let holds = Mutex::new(wake_holds);
            move || {
                let _ = at.lock().unwrap().send(());
                let _ = holds.lock().unwrap().recv();
            }
        };
        let mut n = Notes::new(Some(lib.clone()));
        n.set_times_wake(wake);
        // The read's work parks until the poll says where it is.
        let open_work = crate::notes::test_gates::arm_work(&lib);
        n.show(true);
        // The first poll: the read still runs, the job stays for the next wake.
        assert!(!n.take_times(), "the read is still running");
        // The second poll, with the read ending inside it: at the poll's gate the test
        // opens the work, waits for the held wake — the result is in place, the running
        // flag is still up, and no wake can follow this one — then lets the poll go on
        // with the wake still held.
        let (poll_at, poll_here) = channel::<()>();
        let (go_at, go_here) = channel::<()>();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                poll_here
                    .recv_timeout(WAIT)
                    .expect("the poll reached its gate");
                drop(open_work);
                wake_at_rx.recv_timeout(WAIT).expect("the wake fired");
                drop(go_at);
            });
            crate::notes::test_gates::poll::set(move || {
                let _ = poll_at.send(());
                let _ = go_here.recv();
            });
            assert!(
                n.take_times(),
                "a result that landed between the looks is taken"
            );
        });
        assert_eq!(
            n.age(&budget, now),
            Some("1 mo".to_string()),
            "the times that landed are the ones applied"
        );
        // The wake may return: the read's thread has nothing left to wait for.
        drop(open_wake);
    }
}
