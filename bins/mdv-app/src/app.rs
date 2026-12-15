//! The window and its event loop: start-up, frame composition, input, commands and timers.
//!
//! **Frames.** The window is five regions (title row, command bar, Files, Outline, page) plus
//! overlays (menus, dialogs, toast, link hint, tooltip). Each region has a signature: a hash of
//! everything it shows. A frame redraws only the regions whose signature changed (the page also
//! whenever the workspace says it is dirty), redraws overlays together with every region under
//! them, and sends only the redrawn rows to the screen. A wheel step therefore costs the page
//! region and whatever overlays sit on it. The composed `screen` bitmap is kept between frames.
//!
//! **Idle.** The loop waits for events; it wakes on a timer only for something pending (caret
//! blink while the find box has focus, a tooltip delay, the toast expiring, drag auto-scroll,
//! unloading idle tabs, saving the window size after a resize, and every 5 s
//! while a tab shows the editor's live text: asking, on a helper thread, if the editor is there).

use crate::args::{Args, ShotDialog, ShotMenu};
use crate::chrome::{self, Ctx};
use crate::gfx::{Face, Gfx, Painter, Rect};
use crate::keys::{self, KeyName, Mods};
use crate::overlays::{self, Bubble};
use crate::page;
use crate::panes;
use crate::platform;
use crate::textfield::EditKey;
use crate::theme::{self, Palette};
use crate::ui::{
    Act, Areas, BarItem, Dialog, DialogKind, Drag, Hit, Keyed, PAGE_MIN, PANE_MAX, PANE_MIN, Popup,
    PopupKind, REGIONS, Region, Scroller, Side, Ui,
};
use crate::updater;
use crate::workspace::{Click, LinkOutcome, NoteAction, StatusLine, ThemeChoice, Workspace};
use mdshared_app::sister::Request;
use mdshared_ui::anim::{Animator, Id};
use mdshared_ui::corners::Corners;
use mdshared_ui::overlay::{RichToast, Toast, ToastHit};
use mdview::commands::CommandId as C;
use mdview::watch::FileWatcher;
use mdview_render::Bitmap;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, KeyEvent, MouseButton, MouseScrollDelta, StartCause, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{
    CursorIcon, ResizeDirection, Theme as WinTheme, Window, WindowId, WindowLevel,
};

#[cfg(test)]
mod bar_tests;
mod cards;
mod commands;
mod crash;
pub use crash::crash_dir;
mod export;
#[cfg(test)]
mod frost_tests;
mod input;
mod library;
#[cfg(test)]
mod library_tests;
#[cfg(test)]
mod menu_glass_tests;
#[cfg(test)]
mod menu_join_tests;
mod modal;
#[cfg(test)]
mod motion_tests;
mod slides;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod toast_tests;
#[cfg(test)]
mod toolkit_routes_tests;
#[cfg(test)]
mod update_tests;

/// Over a vertical scrollbar at the window's right edge the east resize band is only this wide
/// (px), so the thumb, which starts 3 px in, can be grabbed.
const SCROLLBAR_EDGE: f32 = 3.0;
/// The editor, as the hand-off names it.
const EDITOR: &str = "mdedit";
/// How long a closing window waits for the editor to be told of the tabs it asked for: the
/// process ends after it, and its listener with it.
const EDITOR_CLOSE_WAIT: Duration = Duration::from_millis(500);
const AUTOSCROLL_TICK: Duration = Duration::from_millis(16);
const IDLE_CHECK: Duration = Duration::from_secs(30);
/// While a tab shows the editor's text: how often to ask whether the editor still answers.
const SISTER_CHECK: Duration = Duration::from_secs(5);
/// While animated images are on the page and the window may be covered: how often to look
/// again, and how long an answer is kept. Nothing runs without an animated image.
const COVER_CHECK: Duration = Duration::from_secs(1);
const IDLE_UNLOAD: Duration = Duration::from_secs(60);
const SIZE_SAVE_DELAY: Duration = Duration::from_millis(800);
/// How long the page's refinement may run between events: short enough that input waiting
/// behind it is not noticed.
const REFINE_SLICE: Duration = Duration::from_millis(4);
/// One wheel notch scrolls this many of the workspace's line steps (48 logical px each).
const WHEEL_LINES: f32 = 2.0;
/// Pane wheel step, logical px per notch.
const PANE_WHEEL: f32 = 90.0;
/// Pointer travel that still counts as the same spot for a double click.
pub(crate) const CLICK_SLOP: f32 = 4.0;
/// The watcher follows the indexed notes of the open folder up to this many, so a note saved
/// anywhere in it refreshes the backlinks. A larger folder is refreshed by the other wakes only.
const WATCHED_NOTES: usize = 5_000;
/// The most folders below the open one that are followed, for a note or a folder made in them.
const WATCHED_NOTE_FOLDERS: usize = 1_000;

/// How long a file watcher wake waits for the rest of a burst of changes.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// How long after launch the hidden first frame waits for the active tab's document, read on a
/// worker while the window is made (mdedit's `LOAD_WAIT`). A file slower than that shows its
/// tab with an empty page, and the page when it arrives.
const LOAD_WAIT: Duration = Duration::from_millis(400);

pub enum Wake {
    /// The single-instance listener queued paths.
    Instance,
    /// macOS asked the application to open files (Finder, Open With, the Dock icon).
    Open(Vec<PathBuf>),
    /// An item of the macOS menu bar the application answers.
    Menu(mdshared_ui::menu_bar::AppCommand),
    /// The file watcher saw a change.
    Files,
    /// A remote image finished downloading.
    Images,
    /// The note index (wiki-links, backlinks) was built or refreshed.
    Notes,
    /// Find in folder has results waiting.
    FolderSearch,
    /// The animation thread has a frame ready.
    Animation,
    /// The system's wish for less motion changed (`platform::watch_motion_reduced`).
    Motion,
    /// A helper thread has read a file for a hover card.
    Preview,
    /// An updater thread has an answer.
    Update(updater::Event),
    /// The guarded session's installation finished (`updater::Guarded::spawn_install`).
    Installed(Result<(), updater::InstallError>),
    /// The helper thread asked whether a window of mdedit still answers: true if one does.
    Sister(bool),
    /// A file or folder dialog, which runs on a helper thread off Windows, was closed.
    #[cfg(not(windows))]
    Dialog(DialogAnswer),
    /// Export as HTML or Print made progress on its helper thread.
    Export(export::Progress),
    /// The helper thread found where the notes library is, as the window started.
    Library(crate::notes::Found),
    /// The notes library's times were read on their thread (`notes.rs`).
    LibraryTimes,
    /// The worker saved an open in this library's log.
    LibraryLogged(PathBuf),
    /// The library's log of opens could not be written by its worker:
    /// the text says why, for the status strip.
    LibraryLog(String),
    /// The open-log worker has finished every open accepted before closing.
    LibraryLogDrained,
    /// A library edit finished on its worker.
    LibraryWritten(Result<crate::notes::Written, crate::notes::WriteError>),
    /// The workspace opened a tab of, or wrote, a file the notes library lists.
    Note(crate::workspace::NoteEvent),
    /// A file was read and parsed on its worker (`workspace/load.rs`).
    Loaded,
}

/// What another thread wakes the loop with: winit's proxy in a window; in a test, a channel the
/// test reads, so that the window's own start (`loop_ready`) is driven as `run` makes it (review
/// of the audit 4 fixes, W2).
#[derive(Clone)]
pub(crate) enum LoopProxy {
    Loop(EventLoopProxy<Wake>),
    #[cfg(test)]
    Test(std::sync::mpsc::Sender<Wake>),
}

impl LoopProxy {
    /// Sends `wake` to the loop: false when the loop has ended.
    pub(crate) fn send_event(&self, wake: Wake) -> bool {
        match self {
            LoopProxy::Loop(proxy) => proxy.send_event(wake).is_ok(),
            #[cfg(test)]
            LoopProxy::Test(tx) => tx.send(wake).is_ok(),
        }
    }
}

/// What a closed file dialog chose.
#[cfg(not(windows))]
pub enum DialogAnswer {
    Files(Vec<PathBuf>),
    Folder(Option<PathBuf>),
}

fn sig<T: Hash>(t: T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

/// A tab the editor asked this window to show ([`App::editor_asked`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct EditorTab {
    /// The file as the editor named it, which its `closed` names back; empty for a document
    /// that has no file.
    path: PathBuf,
    /// The editor's name for a document that has no file.
    doc: Option<String>,
    /// `path` resolved when the editor asked, which is what the tabs are compared with on every
    /// turn of the loop: nothing is asked of the disk there (audit 4, E1).
    file: PathBuf,
}

#[derive(Default, Clone, Copy)]
struct FrameTimes {
    layout: Duration,
    paint: Duration,
    compose: Duration,
    /// Copying changed rows into the window's buffer (ours) and handing them to the OS.
    copy: Duration,
    present: Duration,
    rows: u32,
}

struct App {
    started: Instant,
    args: Args,
    ws: Workspace,
    ui: Ui,
    /// A released picture click waiting to see whether it is part of a double click.
    picture_click: Option<(mdview_render::ImageHit, Instant, crate::zoom::Origin)>,
    /// Notes row indices belong to the drawn pane and may change on an async rebuild.
    notes_drawn_stamp: u64,
    notes_press_stamp: Option<u64>,
    window: Option<Rc<Window>>,
    /// Where the window was before the editor's "Preview side by side" placed it, while it is
    /// still there.
    tiling: mdshared_ui::place::Tiling,
    /// What the window was placed for: the file (resolved when it was placed, as it is looked
    /// for on every turn of the loop), or the editor's name for a document that has no file.
    /// When no tab shows it any more the arrangement is over.
    placed_for: Option<(std::path::PathBuf, Option<String>)>,
    /// The files, and the editor's names of documents that have no file, that the editor asked
    /// this window to show, while a tab shows each. When one is closed the editor is told
    /// (`closed`), so that its preview of it ends.
    editor_shown: Vec<EditorTab>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    proxy: Option<LoopProxy>,
    /// The settings file of mdedit's that names the notes library, decided from the environment
    /// as the window is made and read only on the helper thread (`look_for_library`); `None`
    /// when this run has no library (a scratch or session-less run without `MDEDIT_SETTINGS`).
    library_settings: Option<PathBuf>,
    /// The library has been looked for ([`App::library_found`]): an open before that waits
    /// in `opens_waiting` for the folder to log it in.
    library_looked: bool,
    library_writing: bool,
    library_exit_notice_until: Option<Instant>,
    library_io: Option<library::LibraryIo>,
    open_log: Option<std::sync::mpsc::Sender<library::OpenLogWork>>,
    open_log_draining: bool,
    opens_waiting: Vec<(PathBuf, std::time::SystemTime)>,
    /// A file or folder dialog is open (off Windows, where it runs beside the window); a second
    /// request is ignored until its answer arrives.
    #[cfg(not(windows))]
    dialog_open: bool,
    /// An export or print is under way on its helper thread; a second request waits for it.
    exporting: bool,
    /// Where print copies go instead of the live place; set by tests so none can reach real data.
    print_root: Option<PathBuf>,
    incoming: Option<Receiver<Request>>,
    watcher: Option<FileWatcher>,
    /// The folders the watcher follows for the Files pane: the tree's root and expanded folders
    /// while the pane is open.
    tree_dirs: Vec<PathBuf>,
    session: Option<PathBuf>,
    /// What a crash report would say mdview was doing, as last set.
    crash_key: crash::CrashKey,
    screen: Bitmap,
    gfx: Gfx,
    pal: Palette,
    system_dark: bool,
    scale: f32,
    /// Device px.
    size: (u32, u32),
    maximized: bool,
    /// The maximize button's rectangle last given to the snap-layouts hook (`None` is a value
    /// too: "not answering"); the outer `None` is "nothing given yet".
    snap_sent: Option<Option<Rect>>,
    /// The window's drop shadow (Linux: KWin's protocol, or the client-drawn margin where the
    /// compositor has none); `None` everywhere else. With the margin, `size` is the CONTENT size
    /// (the surface minus the margin on every side) and `present` puts the content inside it.
    /// Dropping it would remove the KWin shadow, so it lives as long as the window.
    shadow: Option<mdshared_ui::shadow::Shadow>,
    /// The "Window backdrop" setting at work (Windows 11): idle unless the setting is on.
    frost: crate::frost::Frost,
    /// Whether the window has the keyboard; a window that never heard otherwise has it.
    focused: bool,
    areas: Areas,
    hits: [Vec<(Hit, Rect)>; 5],
    overlay_hits: Vec<(Hit, Rect)>,
    sigs: [u64; 5],
    overlay_sig: u64,
    overlay_bounds: Vec<Rect>,
    drawn_overlays: DrawnOverlays,
    drawn_theme_choice: ThemeChoice,
    /// Redraw everything next frame (size, scale or theme changed).
    full: bool,
    /// Something happened that may change what is shown.
    wants_frame: bool,
    /// A redraw this app asked for is on its way. A `RedrawRequested` that arrives without it
    /// comes from the system (the window was shown, restored or uncovered), which has dropped
    /// what the window showed, so the whole frame goes out again even though nothing changed.
    requested: bool,
    expose: bool,
    first: bool,
    exit: bool,
    /// The file to start once the window is closed: set by a Restart that was carried out.
    restart: Option<PathBuf>,
    mods: Mods,
    /// macOS: the left press held now was made with the Control key, which a Mac takes for a
    /// right click; its release is not a left release.
    control_click: bool,
    /// A trackpad pinch on its way to the next zoom step.
    pinch: mdshared_ui::window::PinchZoom,
    /// The mouse in the find box: clicks, drags and the scroll past its ends (`find_hit`).
    find_pointer: crate::textfield::Pointer,
    /// The pointer on each scroller's bar (toolkit `scroll::BarPointer`).
    bar_ptrs: crate::ui::BarPointers,
    /// The updater's session, made once, the first time it is needed (`updater::session`):
    /// the installation as this process found it.
    update_session: Option<Result<updater::Guarded, updater::InstallError>>,
    cursor: CursorIcon,
    last_title: String,
    /// The active file, to follow it in the Files tree when it changes.
    last_active: Option<PathBuf>,
    last_heading: Option<usize>,
    /// The tab `last_heading` was computed for: a heading index means nothing across tabs.
    last_heading_tab: Option<usize>,
    toast_until: Option<Instant>,
    size_save_due: Option<Instant>,
    idle_due: Option<Instant>,
    /// When to ask next whether the editor answers; `Some` only while a tab is live.
    sister_due: Option<Instant>,
    /// When the watcher's wake is looked at: a short wait that folds a burst of changes into one check.
    watch_due: Option<Instant>,
    /// A helper thread is asking now.
    sister_asking: bool,
    /// Rows of the page viewport (device px, first and one past the last) where an animated
    /// image went to its next frame since the last frame was drawn.
    anim_rows: Option<(u32, u32)>,
    /// A partial page draw found more changed than its rows; the page is drawn whole next.
    page_again: bool,
    /// The system says the window is completely covered.
    occluded: bool,
    /// An animated image was on the page at the last look: whether the window is covered is
    /// worth asking (Windows never reports it).
    anim_seen: bool,
    /// The last answer to "is the window covered", and when it was asked.
    covered: Option<(Instant, bool)>,
    /// `--scroll-steps`: steps left and the frame times taken.
    steps: Option<u32>,
    step_times: Vec<FrameTimes>,
    trace: bool,
    /// Ctrl+wheel and trackpad deltas below one notch, kept until they add up.
    wheel_rest: f32,
    /// The window's own motion (`crate::motion`): what is on its way, and when the next frame
    /// of it is due. `None` once nothing moves, so an idle window keeps no timer.
    anim: Animator,
    anim_due: Option<Instant>,
    /// A run that must not depend on time (a shot, the scroll steps, a test): nothing moves.
    still: bool,
    /// The frames' time when it is not the real one: a test's, or a shot of a menu mid-fade.
    frame_clock: Option<Instant>,
    /// How present the open menu and its submenu are this frame, 0 to 1.
    menu_t: (f32, f32),
    /// How present the palette is this frame, 0 to 1 (it closes at once, so there is no 0
    /// while it is open), and this opening of it: a palette opened again fades in again.
    palette_t: f32,
    palette_serial: u64,
    /// How present the Settings dialog is this frame, 0 to 1 (it closes at once, so there is no
    /// 0 while it is open), and this opening of it: opened again it fades in again.
    settings_t: f32,
    #[cfg(test)]
    settings_snapshot_pixels: usize,
    settings_serial: u64,
    /// The frame the window showed before a light/dark change, blended back over each frame of
    /// the change: the whole window, `4 * w * h` bytes, held only while it fades.
    theme_fade: Option<mdshared_ui::anim::Snapshot>,
    /// This light/dark change; a new one starts its own fade.
    theme_serial: u64,
    /// How high each notice bar shows this frame: the page is laid out under them.
    bars: page::Bars,
    /// Frames composed so far: the first one has the bars the window starts with in place.
    frames: u64,
    /// How present the tooltip is this frame, 0 to 1 (0: none shows).
    tip_t: f32,
    /// The settings the dialog changed while `motion::SETTINGS` was in flight: each one's row
    /// is where a switch slides or a segment moves, and all of them are drawn again on the
    /// frames of it. Cleared when the group settles and when the dialog opens or closes.
    settings_changed: Vec<u32>,
    /// The system's wish for less motion is watched (from the first frame on).
    motion_watched: bool,
    /// The toasts on screen and leaving (`crate::motion::toasts`), the status line they were
    /// last brought up to date with, and this frame's: each one's key, toast, presence and lift.
    toasts: mdshared_ui::anim::stack::Stack<Note>,
    toast_seen: Option<StatusLine>,
    toast_frame: Vec<(u64, Note, f32, f32)>,
    /// This frame's toasts as drawn: each one's key, its placed toast and its presence.
    toast_placed: Vec<(u64, RichToast, f32)>,
    /// The toast and the part of it under the pointer, for a toast with a link.
    toast_hover: Option<(u64, ToastHit)>,
    /// What a toast's "Show in folder" would have shown, in a test.
    #[cfg(test)]
    revealed: Vec<PathBuf>,
    /// Makes a test's reveal fail, as when the file is gone.
    #[cfg(test)]
    reveal_fails: bool,
    /// A shot part way through a motion: it moves whatever the setting and the system say.
    forced_motion: bool,
    /// The system's contrast theme as a test gives it; `None` reads the platform's answer. Only
    /// the settings dialog ever asks (see `high_contrast`).
    contrast: Option<bool>,
    /// How many times the system's contrast theme was read (tests see that a closed Settings
    /// asks for none).
    #[cfg(test)]
    contrast_reads: u32,
    /// How many hand-overs asked to focus the window (tests see that a `--behind` run asks for
    /// none). The decision is made whether or not a window is there to raise.
    #[cfg(test)]
    hand_overs_focused: u32,
    /// The system's wish for less motion as a test gives it; `None` reads the platform's answer.
    /// A test's frames must not depend on the machine's setting.
    #[cfg(test)]
    reduced: Option<bool>,
}

impl App {
    fn new(args: Args, ws: Workspace, session: Option<PathBuf>) -> App {
        // Which settings file names the library is a matter of the environment alone: nothing
        // on disk is read here.
        let library_settings = crate::notes::library_settings(session.as_deref());
        App::with_library_settings(args, ws, session, library_settings)
    }

    /// [`new`](Self::new), with the settings file of mdedit's that names the library given
    /// rather than taken from the environment: a test's window has its own, and no other test
    /// sees it, as a process-wide `MDEDIT_SETTINGS` would be seen (review of the audit 4 fixes,
    /// T5).
    fn with_library_settings(
        args: Args,
        ws: Workspace,
        session: Option<PathBuf>,
        library_settings: Option<PathBuf>,
    ) -> App {
        let system_dark = platform::system_is_dark();
        let trace = std::env::var_os("MDVIEW_TRACE").is_some();
        let args_still = args.shot.is_some() || args.scroll_steps.is_some() || cfg!(test);
        let mut ui = Ui::new();
        // A shot has no loop to wait in, so it looks for the library now; a window looks on a
        // helper thread once it runs (`look_for_library`), so neither mdedit's settings file nor
        // the folder it names is on the way to the first frame (audit 4, E12).
        if args.shot.is_some() {
            let dir = crate::notes::library_dir(library_settings.as_deref());
            ui.notes = crate::notes::Notes::new(dir);
        }
        App {
            started: Instant::now(),
            steps: args.scroll_steps,
            args,
            ws,
            ui,
            picture_click: None,
            notes_drawn_stamp: 0,
            notes_press_stamp: None,
            window: None,
            tiling: Default::default(),
            placed_for: None,
            editor_shown: Vec::new(),
            surface: None,
            proxy: None,
            library_settings,
            library_looked: false,
            library_writing: false,
            library_exit_notice_until: None,
            library_io: None,
            open_log: None,
            open_log_draining: false,
            opens_waiting: Vec::new(),
            #[cfg(not(windows))]
            dialog_open: false,
            exporting: false,
            print_root: None,
            incoming: None,
            watcher: None,
            watch_due: None,
            tree_dirs: Vec::new(),
            session,
            crash_key: crash::CrashKey::default(),
            screen: Bitmap::new(1, 1),
            gfx: Gfx::new(),
            pal: theme::DARK,
            system_dark,
            scale: 1.0,
            size: (1, 1),
            maximized: false,
            snap_sent: None,
            shadow: None,
            frost: crate::frost::Frost::default(),
            focused: true,
            areas: Areas::default(),
            hits: Default::default(),
            overlay_hits: Vec::new(),
            sigs: [0; 5],
            overlay_sig: 0,
            overlay_bounds: Vec::new(),
            drawn_overlays: DrawnOverlays::default(),
            drawn_theme_choice: ThemeChoice::System,
            full: true,
            wants_frame: true,
            requested: false,
            expose: false,
            first: true,
            exit: false,
            restart: None,
            mods: Mods::default(),
            control_click: false,
            pinch: Default::default(),
            find_pointer: crate::textfield::Pointer::new(
                platform::double_click_time(),
                (CLICK_SLOP, CLICK_SLOP),
            ),
            bar_ptrs: crate::ui::BarPointers::new(),
            update_session: None,
            cursor: CursorIcon::Default,
            last_title: String::new(),
            last_active: None,
            last_heading: None,
            last_heading_tab: None,
            toast_until: None,
            size_save_due: None,
            idle_due: None,
            sister_due: None,
            sister_asking: false,
            anim_rows: None,
            page_again: false,
            occluded: false,
            anim_seen: false,
            covered: None,
            step_times: Vec::new(),
            trace,
            wheel_rest: 0.0,
            anim: Animator::new(),
            anim_due: None,
            still: args_still,
            frame_clock: None,
            menu_t: (1.0, 1.0),
            palette_t: 1.0,
            palette_serial: 0,
            settings_t: 1.0,
            #[cfg(test)]
            settings_snapshot_pixels: 0,
            settings_serial: 0,
            theme_fade: None,
            theme_serial: 0,
            bars: page::Bars::FULL,
            frames: 0,
            motion_watched: false,
            tip_t: 0.0,
            settings_changed: Vec::new(),
            toasts: crate::motion::toasts(),
            toast_seen: None,
            toast_frame: Vec::new(),
            toast_placed: Vec::new(),
            toast_hover: None,
            #[cfg(test)]
            revealed: Vec::new(),
            #[cfg(test)]
            reveal_fails: false,
            forced_motion: false,
            contrast: None,
            #[cfg(test)]
            contrast_reads: 0,
            #[cfg(test)]
            hand_overs_focused: 0,
            #[cfg(test)]
            reduced: None,
        }
    }

    /// Applies the arguments that shape the first state: theme, zoom, folder, panes, files.
    fn setup(&mut self) {
        let a = self.args.clone();
        self.ws.set_system_dark(self.system_dark);
        self.ws.set_library_offered(self.ui.notes.available);
        if a.notes_face {
            self.ui.notes.show(true);
        }
        if let Some(dark) = a.dark {
            self.ws.set_theme_choice(if dark {
                ThemeChoice::Dark
            } else {
                ThemeChoice::Light
            });
        }
        if let Some(z) = a.zoom {
            self.ws.set_zoom(z);
        }
        if let Some(font) = &a.page_font {
            self.ws.set_font(false, font);
        }
        if let Some(font) = &a.code_font {
            self.ws.set_font(true, font);
        }
        if let Some(width) = a.page_width {
            self.ws.set_page_width(width);
        }
        let (files, outline) = self.ws.panes();
        self.ui.panes.files = a.files_pane.unwrap_or(files);
        self.ui.panes.outline = a.outline_pane.unwrap_or(outline);
        let (files_w, outline_w) = self.ws.pane_widths();
        let width = |saved: Option<u32>, default: f32| {
            saved.map_or(default, |w| (w as f32).clamp(PANE_MIN, PANE_MAX))
        };
        self.ui.panes.files_w = width(files_w, self.ui.panes.files_w);
        self.ui.panes.outline_w = width(outline_w, self.ui.panes.outline_w);
        if let Some(folder) = &a.folder {
            self.ws
                .set_folder(Some(mdview::files::canonical_or_absolute(folder)));
        }
        self.ui
            .tree
            .set_root(self.ws.folder().map(Path::to_path_buf));
        for f in &a.files {
            let _ = self.ws.open(f);
        }
        if a.shot.is_some() {
            // A shot has no event loop to wait for the indexer in.
            self.ws.index_notes_now();
        }
        if let Some(q) = &a.find {
            self.ui.find.set_text(q);
            self.ws.find_set(q);
        }
        self.ui.focus_mode = a.focus_mode;
        if let Some(n) = a.present {
            self.present_begin();
            if let Some(show) = self.ui.present.as_mut() {
                show.go(n - 1);
                if a.present_select {
                    show.select_all();
                }
                if a.present_overview {
                    show.open_overview();
                }
            }
        }
        if let Some(stage) = &a.update_bar {
            self.ws.preview_update(stage);
        }
        if let Some(backdrop) = a.backdrop {
            self.ws.set_backdrop(backdrop);
        }
        if a.load_remote {
            self.ws.allow_remote(false);
        }
        self.ws.clear_status();
        self.sync_theme();
    }

    /// Ends the app: the window's size and the session are saved and the loop is told to stop.
    /// Once only, however often it is asked.
    fn finish(&mut self, event_loop: &ActiveEventLoop) {
        if event_loop.exiting() || !self.ready_to_exit(Instant::now()) {
            return;
        }
        self.closing();
        event_loop.exit();
    }

    fn ready_to_exit(&self, now: Instant) -> bool {
        self.exit
            && !self.library_writing
            && self.opens_waiting.is_empty()
            && !self.open_log_draining
            && self
                .library_exit_notice_until
                .is_none_or(|until| now >= until)
    }

    /// What the window does as it closes, before the loop stops: its size and the session are
    /// saved, and the editor is told that every tab it asked for is closed with it (its
    /// previews end now, not when it next finds this process gone).
    fn closing(&mut self) {
        if !self.leave_side_by_side() {
            self.save_size();
        }
        if let Err(e) = self.ws.save_session() {
            eprintln!("mdview: could not save the session: {e}");
        }
        self.tell_editor_all_closed(EDITOR_CLOSE_WAIT);
    }

    fn redraw(&mut self) {
        self.wants_frame = true;
    }

    fn logical(&self) -> (f32, f32) {
        (
            self.size.0 as f32 / self.scale,
            self.size.1 as f32 / self.scale,
        )
    }

    fn sync_theme(&mut self) {
        let dark = self.ws.theme().name == mdview_render::DARK.name;
        let pal = if dark { theme::DARK } else { theme::LIGHT };
        let closed =
            (self.theme_fade.is_some() || pal != self.pal) && self.drawn_overlays.closed_in(self);
        if closed && self.theme_fade.is_some() {
            self.theme_fade = None;
            self.full = true;
        }
        if pal != self.pal {
            self.end_held();
            self.ui.last_press = None;
            // A light/dark change crossfades from the frame the window shows now — still the old
            // palette's, since every frame draws into this one bitmap. Release any earlier
            // snapshot before copying it. Slides don't blend; neither does frosted chrome,
            // whose mark would be decoded against a different palette's key.
            self.theme_fade = None;
            let (w, h) = (self.screen.width, self.screen.height);
            if self.anim.animates()
                && self.frames > 0
                && !self.presenting()
                && self.frost.key().is_none()
                && !self.screen.pixels.is_empty()
                && (w, h) == (self.size.0.max(1), self.size.1.max(1))
                // Four bytes per pixel; keep the snapshot to at most 15.625 MiB.
                && u64::from(w) * u64::from(h) <= 2560 * 1600
            {
                if closed {
                    // Repaint without the dismissed overlay in the old palette, including the
                    // document and theme label. This pass is never presented on its own.
                    self.ws.paint_theme = Some((self.drawn_theme_choice, self.pal.dark));
                    self.full = true;
                    self.paint_frame();
                    self.ws.paint_theme = None;
                }
                self.theme_fade = Some(mdshared_ui::anim::Snapshot::take(
                    &self.screen,
                    0,
                    0,
                    w as i32,
                    h as i32,
                ));
                self.theme_serial += 1;
            }
            self.pal = pal;
            self.full = true;
            #[cfg(windows)]
            if let Some(w) = &self.window {
                style(w, dark, Corners::from_setting(self.ws.corners()));
            }
        }
    }

    /// Blends the frame the window showed before a light/dark change back over this one for the
    /// length of the fade. Drop the snapshot when the fade ends, the window changes size or
    /// frost comes on.
    fn theme_frame(&mut self) {
        let Some(under) = self.theme_fade.take() else {
            return;
        };
        // Don't ask for progress when there is nothing more to blend: an asked name is a value
        // in flight. Frost may have just come on in sync_frost, after sync_theme saw it off.
        if !under.fits(&self.screen) || self.frost.key().is_some() {
            return;
        }
        let t = crate::motion::theme(&mut self.anim, self.theme_serial);
        if t >= 1.0 {
            return;
        }
        under.crossfade(&mut self.screen, t);
        self.theme_fade = Some(under);
    }

    /// The "Window backdrop" setting: asks the system when the setting or the focus changed and
    /// repaints everything when the chrome turns frosted or flat. One comparison when it is off.
    fn sync_frost(&mut self) {
        let want = self.ws.backdrop();
        if !self.frost.concerns(want) {
            return;
        }
        // Without a window (`--shot`) there is nothing to show a backdrop behind.
        let Some(window) = self.window.clone() else {
            return;
        };
        #[cfg(windows)]
        let mut sys = mdshared_ui::frost::WindowSystem(hwnd(&window));
        // KDE Plasma (Wayland) blurs behind the window by a request on its own connection; other
        // desktops answer "not available".
        #[cfg(not(windows))]
        let mut sys = mdshared_ui::frost::BlurSystem(&window);
        let changed = self.frost.sync(want, self.focused, &self.pal, &mut sys);
        // The window's pixels carry alpha while the chrome is frosted (the client-drawn margin of
        // the shadow needs it too), or the compositor blurs behind an opaque rectangle. Patched
        // softbuffer; Windows does not use it.
        #[cfg(not(windows))]
        if let Some(surface) = self.surface.as_mut() {
            surface.set_premultiplied_alpha(
                self.frost.wants_alpha() || self.shadow.as_ref().is_some_and(|s| s.wants_alpha()),
            );
        }
        if changed {
            // Every mark goes: the regions put theirs back when they are drawn frosted.
            for px in self.screen.pixels.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            self.full = true;
            self.expose = true;
        }
    }

    // ---- frame ---------------------------------------------------------------------------------

    fn region_sig(&mut self, r: Region, rect: Option<Rect>) -> u64 {
        let ui = &self.ui;
        let hov = |h: Option<Hit>| h.filter(|h| h.region() == Some(r));
        let common = (
            rect.map(|r| (r.x.to_bits(), r.y.to_bits(), r.w.to_bits(), r.h.to_bits())),
            hov(ui.hover),
            hov(ui.pressed),
        );
        match r {
            Region::Title => {
                let missing: Vec<(bool, bool)> = self
                    .ws
                    .tabs()
                    .iter()
                    .map(|t| (t.is_missing(), t.is_live()))
                    .collect();
                let drag = match ui.drag {
                    Some(Drag::Tab { index, moving, .. }) => Some((index, moving)),
                    _ => None,
                };
                sig((
                    common,
                    self.maximized,
                    ui.focus_mode,
                    self.ws.labels(),
                    self.ws.active(),
                    missing,
                    drag,
                ))
            }
            Region::Bar => sig((
                common,
                (self.ws.zoom(), self.ws.page_width() as u8),
                self.ws.theme_choice() as u8,
                ui.find.text(),
                ui.find.caret(),
                ui.find_focused,
                (
                    ui.find_focused && ui.caret_on,
                    ui.find.preedit().map(|p| (&p.text, p.cursor)),
                ),
                self.ws.find_label(),
                ui.panes.files,
                ui.panes.outline,
                ui.focus_mode,
                ui.popup_kind(),
            )),
            Region::Files => {
                let active = self.ws.active_tab().map(|t| t.path().to_path_buf());
                let drag = matches!(
                    ui.drag,
                    Some(Drag::Splitter {
                        side: Side::Files,
                        ..
                    }) | Some(Drag::Bar(Scroller::Pane(Side::Files)))
                );
                // The held row of the Notes face and where it would land: the pane follows the
                // pointer while a drag is on (the ghost and the drop line).
                let notes_drag = ui.notes_drag.is_dragging().then(|| {
                    sig((
                        ui.notes_drag.source(),
                        ui.notes_drag.target(),
                        ui.notes_drag
                            .pointer()
                            .map(|p| (p.0.to_bits(), p.1.to_bits())),
                    ))
                });
                sig((
                    common,
                    ui.tree.root(),
                    ui.tree.rows().len(),
                    ui.notes.sig(),
                    self.tree_sig(),
                    active,
                    ui.panes.files_scroll.to_bits(),
                    drag,
                    notes_drag,
                ))
            }
            Region::Outline => {
                let titles: Vec<(u8, &str)> = self
                    .ws
                    .outline()
                    .iter()
                    .map(|e| (e.level, e.title))
                    .collect();
                let drag = matches!(
                    ui.drag,
                    Some(Drag::Splitter {
                        side: Side::Outline,
                        ..
                    }) | Some(Drag::Bar(Scroller::Pane(Side::Outline)))
                );
                let backlinks: Vec<(&str, &str)> = self
                    .ws
                    .backlinks()
                    .iter()
                    .map(|b| (b.shown.as_str(), b.context.as_str()))
                    .collect();
                sig((
                    common,
                    self.ws.active(),
                    titles,
                    backlinks,
                    self.ws.current_heading(),
                    ui.panes.outline_scroll.to_bits(),
                    ui.outline_focus,
                    drag,
                ))
            }
            Region::Page => {
                let drag = matches!(ui.drag, Some(Drag::Bar(Scroller::Page)));
                let missing = self.ws.active_tab().map(|t| t.is_missing());
                let recents = if self.ws.active().is_none() {
                    sig(self.ws.recents())
                } else {
                    0
                };
                let update = self.ws.update_bar().map(|stage| {
                    // The Restart button comes and goes with the file there is to start.
                    (
                        format!("{stage:?}"),
                        self.ws.update_relaunch_target().is_some(),
                    )
                });
                let crash = (self.ws.crash_report().is_some(), self.ws.stale_offer());
                // The code box whose copy button shows, and its check mark.
                let vr = page::viewport_bars(&self.ws, self.areas.page, self.bars);
                let code = crate::codebtn::spot(&mut self.ws, &self.ui, vr, self.scale)
                    .map(|c| (c.start, self.ui.copied.is_some_and(|(s, _)| s == c.start)));
                sig((
                    common,
                    self.ws.active(),
                    missing,
                    drag,
                    recents,
                    (update, crash),
                    code,
                ))
            }
        }
    }

    /// The tree's visible rows, cheaply: expansion changes alter the count or the order.
    fn tree_sig(&self) -> u64 {
        let rows = self.ui.tree.rows();
        sig(rows
            .iter()
            .map(|r| (r.depth, r.expanded))
            .collect::<Vec<_>>())
    }

    /// The page viewport in device px, and whether there is an active tab to lay out.
    fn page_device(&self) -> (u32, u32) {
        let vr = page::viewport_bars(&self.ws, self.areas.page, self.bars);
        let d = |v: f32| (v * self.scale).round() as i32;
        (
            (d(vr.right()) - d(vr.x)).max(0) as u32,
            (d(vr.bottom()) - d(vr.y)).max(0) as u32,
        )
    }

    /// Composes one frame into `screen` and returns the device-px rows changed. The frame is
    /// one frame of the animator: every value of it is asked between its `begin_frame` and
    /// `end_frame`, and the deadline that gives is the timer `timers` waits for.
    fn compose(&mut self) -> (Vec<(i32, i32, i32, i32)>, FrameTimes) {
        let now = self.frame_clock.unwrap_or_else(Instant::now);
        let policy = crate::motion::policy(self.still, self.ws.motion(), self.forced_motion);
        self.anim.set_policy(policy);
        self.anim.begin_frame(now);
        // The open menus are asked for on every frame they are open, whatever else the frame
        // draws, so none is forgotten and taken for new on a frame that skips the overlays.
        self.menu_t = match self.ui.popup.as_ref() {
            Some(p) => p.presence(&mut self.anim),
            None => (1.0, 1.0),
        };
        // The palette's entrance, asked for on every frame it is open for the same reason.
        self.palette_t = match self.ui.palette.is_some() {
            true => crate::motion::palette(&mut self.anim, self.palette_serial),
            false => 0.0,
        };
        // The Settings dialog's entrance, asked for on every frame it is open: the dim and the
        // card fade in as one thing, and closing is instant.
        self.settings_t = self.ui.settings.as_ref().map_or(1.0, |f| {
            crate::motion::settings(
                &mut self.anim,
                self.settings_serial,
                f.menu_rect().is_some(),
            )
        });
        // The notice bars' entrance, asked every frame: a bar that goes is forgotten instead of
        // playing out, since nothing draws it any more.
        let (update, crash, stale) = (
            self.ws.update_bar().is_some(),
            self.ws.crash_report().is_some(),
            self.ws.stale_offer() > 0,
        );
        self.bars = page::Bars {
            update: self.bar_t("update", update),
            crash: self.bar_t("crash", crash),
            stale: self.bar_t("stale", stale),
        };
        self.sync_toasts(now);
        let done = self.compose_frame();
        self.frames = self.frames.saturating_add(1);
        self.anim_due = self.anim.end_frame();
        // The rows changed while the settings dialog was sliding are kept for its frames, so a
        // change that lands a frame or two into a slide is drawn for as long as the first one
        // moves. Once the group has settled, the next change starts a new list.
        let settings = Id::new(crate::motion::SETTINGS);
        if !(self.anim.group_deadlines().iter()).any(|(g, _)| *g == settings) {
            self.settings_changed.clear();
        }
        done
    }

    /// How present notice bar `key` is, `shown` being whether the workspace has it. A bar that
    /// is there before the window's first frame is in place at once: the frame that shows the
    /// window must not be a slide, and must not jump when the system's wish for less motion is
    /// read after it. A bar that arrives later slides in. A bar that goes is forgotten, so a
    /// later one slides in again.
    fn bar_t(&mut self, key: &str, shown: bool) -> f32 {
        if !shown {
            self.anim.forget(("bar", key));
            return 0.0;
        }
        if self.frames == 0 {
            // At rest, and *tracked*: a track kept for the frames it is seen, so the next frame
            // continues from 1 rather than meeting the bar for the first time and sliding it in.
            self.anim.set(("bar", key), 1.0_f32);
            return 1.0;
        }
        crate::motion::bar(&mut self.anim, key)
    }

    /// Brings the toasts up to date with the status line at `now`, the frame's time, and asks
    /// for this frame of them. Asked on every frame, whatever it draws, so none is forgotten and
    /// taken for new. Each leaves of itself when its time is up; a status cleared sends them
    /// all away.
    ///
    /// A message set by `set_status` takes the place of the toasts showing: the newest shown
    /// one takes its text at once, keeping its presence and its place (a zoom step under key
    /// repeat changes in place, with no exit and no entrance), and the others go at once; with
    /// none shown it comes in as a new toast. One set by `confirm`, a one-shot confirmation,
    /// comes in under them, or keeps the toast of the same text for longer, bringing it back
    /// if it is leaving.
    fn sync_toasts(&mut self, now: Instant) {
        self.toasts.tick(now);
        let line = self.ws.status_line().cloned();
        if line != self.toast_seen {
            match (&line, self.ws.status_expires()) {
                // A message already past its time (set long before this frame) is not shown.
                (Some(s), Some(until)) if until > now => {
                    self.show_toast(Note::of(s), until, s.stack)
                }
                (None, _) => self.toasts.hide_all(),
                _ => {}
            }
            self.toast_seen = line;
        }
        self.toast_frame.clear();
        if self.toasts.is_empty() {
            return;
        }
        // The height of a toast as the toolkit places it (the same for every text).
        let h = mdshared_ui::overlay::TOAST_H;
        let gap = crate::motion::TOAST_GAP;
        let shown = (self.toasts).frame(&mut self.anim, crate::motion::TOASTS, |_| h, gap);
        // The newest first; the stack keeps no more than the most, those leaving included.
        self.toast_frame = (shown.into_iter())
            .map(|s| (s.key, s.item.clone(), s.t, s.lift))
            .collect();
    }

    /// Shows `note` until `until`: under the others when `stack`, in their place otherwise.
    fn show_toast(&mut self, note: Note, until: Instant, stack: bool) {
        if stack {
            // The shared stack makes a new toast wait for the ones above to lift, and not at all
            // when the animator does not animate (shared PR 24), so a still frame has it at once.
            self.toasts.show(note, Some(until));
            return;
        }
        let key = self.toasts.replace_newest(note, Some(until));
        let others: Vec<u64> = (self.toasts.current())
            .map(|(k, _)| k)
            .filter(|k| *k != key)
            .collect();
        for k in others {
            self.toasts.remove(k);
        }
    }

    fn compose_frame(&mut self) -> (Vec<(i32, i32, i32, i32)>, FrameTimes) {
        self.crash_context();
        let start = Instant::now();
        // Text the editor sent since the last frame: one parse, of the newest.
        self.ws.apply_live();
        // A diagram view belongs to its tab, revision and palette. Dismiss it before
        // sync_theme can capture it in the old frame.
        if let Some(view) = &self.ui.zoom
            && let Some(origin) = &view.origin
            && !self.ws.active_tab().is_some_and(|t| {
                let dark = self.ws.theme().name == mdview_render::DARK.name;
                origin.is(t.path(), t.revision(), dark)
            })
        {
            self.close_zoom();
        }
        self.sync_theme();
        self.sync_frost();
        let setup = start.elapsed();
        let (damage, mut times) = self.paint_frame();
        times.layout += setup;
        (damage, times)
    }

    fn paint_frame(&mut self) -> (Vec<(i32, i32, i32, i32)>, FrameTimes) {
        let mut times = FrameTimes::default();
        let t0 = Instant::now();
        let (pw, ph) = (self.size.0.max(1), self.size.1.max(1));
        if self.screen.width != pw || self.screen.height != ph {
            self.screen = Bitmap::new(pw, ph);
            self.full = true;
        }
        // A light/dark change changes every pixel: each frame of it is drawn whole.
        if self.theme_fade.is_some() {
            self.full = true;
        }
        // A presentation is the whole frame.
        if self.ui.present.is_some()
            && let Some(done) = self.compose_present()
        {
            self.drawn_overlays = DrawnOverlays::default();
            self.drawn_theme_choice = self.ws.theme_choice();
            return done;
        }
        let (w, h) = self.logical();
        let areas = Areas::compute(w, h, &self.ui);
        if areas != self.areas {
            self.areas = areas;
            self.full = true;
        }
        // The view follows the window, keeping its diagram inside the new area and device scale.
        if let Some(view) = self.ui.zoom.as_mut() {
            let area = Rect::new(0.0, 0.0, w, h);
            view.set_scale(area, self.scale);
        }
        // Lay the page out first: the outline's current heading and a pending jump depend on it.
        let (vw, vh) = self.page_device();
        if vw > 0 && vh > 0 {
            self.ws.prepare(vw, vh, self.scale);
        }
        self.ws.update_backlinks();
        let current = self.ws.current_heading();
        let tab = self.ws.active();
        if current != self.last_heading || tab != self.last_heading_tab {
            // The outline follows the page, except while the pointer is on it or its size is not
            // known yet (not drawn): then the row is revealed on a later frame. A hidden outline
            // is left as it is, and catches up on the frame that shows it again.
            if self.areas.outline.is_none() {
                // Nothing to move.
            } else if panes::follow_outline_row(&mut self.ui, current.unwrap_or(0)) {
                // Above the first heading nothing is current: the outline is at its top.
                self.last_heading = current;
                self.last_heading_tab = tab;
            } else if self.ui.panes.outline_view <= 0.0
                && panes::outline_has_room(self.areas.outline)
            {
                self.wants_frame = true;
            }
        }
        self.follow_active_file();
        times.layout = t0.elapsed();

        let t1 = Instant::now();
        let mut dirty = [self.full; 5];
        for r in REGIONS {
            let rect = self.areas.region(r);
            let s = self.region_sig(r, rect);
            if s != self.sigs[r.index()] {
                self.sigs[r.index()] = s;
                dirty[r.index()] = true;
            }
        }
        if self.ws.take_dirty() || std::mem::take(&mut self.page_again) {
            dirty[Region::Page.index()] = true;
        }
        // A chevron turning in the Files pane: the pane is drawn on each frame of the turn,
        // whenever the frame comes (one a little before the deadline included).
        let files = Id::new(crate::motion::FILES);
        if self.anim.group_deadlines().iter().any(|(g, _)| *g == files) {
            dirty[Region::Files.index()] = true;
        }
        // So is the title row while one of its hover fills fades.
        let title = Id::new(crate::motion::TITLE);
        if self.anim.group_deadlines().iter().any(|(g, _)| *g == title) {
            dirty[Region::Title.index()] = true;
        }
        for r in REGIONS {
            if self.areas.region(r).is_none() {
                dirty[r.index()] = false;
                self.hits[r.index()].clear();
            }
        }

        // Overlays: lay them out, then redraw every region under them if they or those changed.
        let pal = self.pal;
        let mut bubbles = Vec::new();
        let hints_before;
        let mut toasts = std::mem::take(&mut self.toast_placed);
        {
            let mut p = Painter::new(&mut self.screen, &mut self.gfx, self.scale);
            let page = self.areas.page;
            if let Some(text) = &self.ui.link_hint {
                bubbles.push((Bubble::hint(&mut p, text, page), 1.0));
            }
            // The toasts, each lifted above the ones under it to a whole device pixel (so its
            // text stays on the grid), at its presence. One that would reach above the page
            // (a short window) is left out, except the bottom one: a window however short still
            // shows its one status. Drawn after the link hint and before the tip.
            hints_before = bubbles.len();
            toasts.clear();
            for (key, note, t, lift) in &self.toast_frame {
                let r = note.place(&mut p, page, *lift, self.scale);
                if *lift > 0.0 && r.rect.y < page.y + crate::motion::TOAST_GAP {
                    continue;
                }
                toasts.push((*key, r, *t));
            }
            // The tip fades in as it shows (`motion::TIP`), and goes at once. One name for
            // every tip: a neighbour's, shown at once while one shows, is there at once.
            self.tip_t = match self.ui.tips.shown() {
                Some(tip) => {
                    let t = crate::motion::tip(&mut self.anim);
                    bubbles.push((Bubble::tip(&mut p, &tip.text, tip.anchor, w, h), t));
                    t
                }
                None => 0.0,
            };
            let tab = self.ui.popup_kind().and_then(|kind| match kind {
                PopupKind::Main | PopupKind::Recent => self
                    .areas
                    .bar
                    .and_then(|bar| chrome::bar_menu_tab(&mut p, &self.ws, bar, kind)),
                PopupKind::NotesSort => self
                    .areas
                    .files
                    .and_then(|files| crate::notes::sort_tab(&self.ui, files)),
                _ => None,
            });
            if let Some(popup) = self.ui.popup.as_mut() {
                let room = menu_room(self.areas.title, w, h);
                popup.place_in(&mut p, room, tab);
            }
        }
        self.toast_until = self.toasts.deadline();
        let card = self.card_layout(w, h);
        // A toast touches more as it rises and sinks than at rest.
        let mut bounds: Vec<Rect> = (bubbles.iter())
            .map(|(b, _)| match b.kind {
                mdshared_ui::overlay::Kind::Toast => b.presence_bounds(),
                _ => b.bounds(),
            })
            .collect();
        bounds.extend(toasts.iter().map(|(_, r, _)| r.presence_bounds()));
        bounds.extend(card.iter().map(crate::preview::Layout::bounds));
        if let Some(popup) = &self.ui.popup {
            // Everything a menu touches as it fades in, its shadow and its drop included.
            bounds.push(popup.presence_bounds());
        }
        if self.ui.dialog.is_some() || self.ui.settings.is_some() {
            bounds.push(Rect::new(0.0, 0.0, w, h));
        }
        if self.ui.zoom.is_some() {
            bounds.push(Rect::new(0.0, 0.0, w, h));
        }
        if let Some(p) = self.ui.palette.as_mut() {
            // The card's place is needed here, to redraw what it covers and its shadow; drawing
            // lays it out again. Its presence bounds are the card, shadow and drop as one.
            p.palette
                .layout(Rect::new(0.0, 0.0, w, h), crate::ui::TITLE_H);
            // The query box's edit menu can reach past the card, and the toolkit gives no
            // bounds for it: while it is open, everything is under the palette.
            if p.palette.edit_menu_open() {
                bounds.push(Rect::new(0.0, 0.0, w, h));
            }
            bounds.push(p.palette.presence_bounds());
        }
        let osig = sig((
            bubbles
                .iter()
                .map(|(b, t)| {
                    (
                        b.kind,
                        b.text.as_str(),
                        b.rect.x.to_bits(),
                        b.rect.y.to_bits(),
                        // A toast coming or going is drawn anew on each frame of it.
                        t.to_bits(),
                    )
                })
                .collect::<Vec<_>>(),
            toasts
                .iter()
                .map(|(key, r, t)| {
                    (
                        *key,
                        r.rect.x.to_bits(),
                        r.rect.y.to_bits(),
                        r.rect.w.to_bits(),
                        t.to_bits(),
                    )
                })
                .collect::<Vec<_>>(),
            self.toast_hover,
            card.as_ref().map(crate::preview::Layout::key),
            self.ui.popup.as_ref().map(|p| {
                (
                    p.kind,
                    p.tab.map(|t| t.hit),
                    sig(p.state()),
                    p.access,
                    // A menu fading in is drawn anew on each frame of it.
                    (self.menu_t.0.to_bits(), self.menu_t.1.to_bits()),
                )
            }),
            self.ui.dialog.as_ref().map(|d| {
                (
                    d.kind,
                    d.scroll.to_bits(),
                    self.ui.dlg_hover_row,
                    self.ws.recents().len(),
                )
            }),
            self.ui
                .dialog
                .as_ref()
                .map(|_| (self.ui.hover, self.ui.pressed)),
            // Neither the palette nor the settings dialog says what changed inside: every event
            // they handled raised the tick; the caret's blink is the one thing that changes alone.
            self.ui.modal().then_some((
                self.ui.overlay_tick,
                self.ui.palette.is_some().then_some(self.ui.caret_on),
                // A palette or the settings dialog coming in is drawn anew on each frame of it.
                self.palette_t.to_bits(),
                self.settings_t.to_bits(),
            )),
            self.ui
                .zoom
                .as_ref()
                .map(|z| (z.zoom.to_bits(), z.pan.0.to_bits(), z.pan.1.to_bits())),
            self.ui
                .zoom
                .is_some()
                .then_some((self.ui.hover, self.ui.pressed)),
        ));
        // The settings dialog moving (a switch, a segment, a hover fill): drawn on each frame of
        // it, whenever the frame comes.
        let settings = Id::new(crate::motion::SETTINGS);
        let settings_moving = self.ui.settings.is_some()
            && (self.anim.group_deadlines().iter()).any(|(g, _)| *g == settings);
        // A frame where only the dialog moves redraws the inside of its card alone (below).
        // Everything of it that moves lies in the card, unless a page has a dropdown, whose
        // menu reaches past it: then a frame that leaves the dialog undrawn is not enough.
        let settings_only = settings_moving
            && osig == self.overlay_sig
            && !self.full
            && !(self.ui.settings.as_ref()).is_some_and(has_dropdown);
        // A dialog that moves on a card the clipped frame cannot redraw alone (a dropdown's page)
        // is a change of the overlay on its own: draw it, or it would freeze after its first frame.
        // A menu's row hover fading is the same: the overlays are drawn on each frame of it.
        let menus = Id::new(crate::motion::MENUS);
        let menus_moving = (self.anim.group_deadlines().iter()).any(|(g, _)| *g == menus);
        let overlay_changed =
            osig != self.overlay_sig || (settings_moving && !settings_only) || menus_moving;
        self.overlay_sig = osig;
        let mut under: Vec<Rect> = bounds.clone();
        under.extend(self.overlay_bounds.iter().copied());
        // An animated image's next frame and nothing else: only its rows of the page are drawn
        // and presented, unless an overlay lies over them (then the page goes the usual way).
        let mut page_band: Option<(Rect, (u32, u32))> = None;
        if let Some((a, b)) = self.anim_rows.take()
            && !dirty[Region::Page.index()]
            && self.areas.region(Region::Page).is_some()
            && self.ws.active().is_some()
        {
            let vr = page::viewport_bars(&self.ws, self.areas.page, self.bars);
            let y0 = (vr.y * self.scale).round();
            // A device row to spare on each side, against rounding back and forth.
            let band = Rect::new(
                vr.x,
                (y0 + a as f32 - 1.0) / self.scale,
                vr.w,
                (b.saturating_sub(a) as f32 + 2.0) / self.scale,
            );
            if under.iter().any(|u| overlaps(*u, band)) {
                dirty[Region::Page.index()] = true;
            } else {
                page_band = Some((band, (a, b)));
            }
        }
        let touches = |r: Region, dirty: &[bool; 5]| dirty[r.index()];
        let any_under_dirty = REGIONS.iter().any(|&r| {
            touches(r, &dirty)
                && self
                    .areas
                    .region(r)
                    .is_some_and(|rr| under.iter().any(|b| overlaps(*b, rr)))
        });
        let draw_overlays = !bounds.is_empty() && (overlay_changed || any_under_dirty || self.full);
        // A frosted menu lays down the blurred copy it took when it opened: content drawn anew
        // where its blur reads (a region whose own state changed, not one redrawn only because
        // the menu over it changed) is a new picture under it, and it takes a new copy.
        if let Some(popup) = self.ui.popup.as_mut() {
            let reach = popup.glass_reach();
            let changed = self.full
                || REGIONS.iter().any(|&r| {
                    dirty[r.index()] && self.areas.region(r).is_some_and(|rr| overlaps(rr, reach))
                });
            if changed {
                popup.under_changed();
            }
        }
        if overlay_changed || any_under_dirty {
            for r in REGIONS {
                if let Some(rr) = self.areas.region(r)
                    && under.iter().any(|b| overlaps(*b, rr))
                {
                    dirty[r.index()] = true;
                }
            }
        }
        self.overlay_bounds = bounds;
        if !self.overlay_bounds.is_empty() || self.ui.dialog.is_none() {
            // Dialog hits are rebuilt whenever overlays draw; with no dialog there are none.
        }
        if self.ui.dialog.is_none() {
            self.overlay_hits.clear();
        }

        // Draw.
        let maximized = self.maximized;
        let (hover, pressed) = (self.ui.hover, self.ui.pressed);
        let mut damage = Vec::new();
        // The page rows a draw of an animation's next frame is limited to.
        let mut partial: Option<(u32, u32)> = None;
        let mut files_drawn = false;
        let mut title_drawn = false;
        let mut menus_drawn = false;
        let mut settings_drawn = false;
        {
            let mut p = Painter::new(&mut self.screen, &mut self.gfx, self.scale);
            // A menu fading in over frosted chrome lets the backdrop through less and less.
            p.set_frost_key(self.frost.key().copied());
            for r in REGIONS {
                let band = page_band.filter(|_| r.index() == Region::Page.index());
                if !dirty[r.index()] && band.is_none() {
                    continue;
                }
                let Some(rect) = self.areas.region(r) else {
                    continue;
                };
                // The whole region, or only the rows an animation changed. Hits are recorded
                // for the whole region either way.
                let band = band.filter(|_| !dirty[r.index()]);
                let clip = band.map_or(rect, |(clip, _)| clip);
                partial = band.map(|(_, rows)| rows);
                damage.push(p.dev_rect(clip));
                let hits = &mut self.hits[r.index()];
                hits.clear();
                let old = p.clip(clip);
                let mut c = Ctx {
                    p: &mut p,
                    pal: &pal,
                    hits,
                    hover,
                    pressed,
                };
                match r {
                    Region::Title => {
                        self.anim.group(crate::motion::TITLE);
                        chrome::draw_title(
                            &mut c,
                            &mut self.anim,
                            &self.ws,
                            &self.ui,
                            rect,
                            maximized,
                        );
                        self.anim.ungroup();
                        title_drawn = true;
                    }
                    Region::Bar => chrome::draw_bar(&mut c, &self.ws, &mut self.ui, rect),
                    Region::Files => {
                        self.anim.group(crate::motion::FILES);
                        panes::draw_files(&mut c, &mut self.anim, &self.ws, &mut self.ui, rect);
                        self.notes_drawn_stamp = self.ui.notes.row_stamp;
                        self.anim.ungroup();
                        files_drawn = true;
                    }
                    Region::Outline => panes::draw_outline(&mut c, &self.ws, &mut self.ui, rect),
                    Region::Page => {
                        times.paint =
                            page::draw_page(&mut c, &mut self.ws, &self.ui, rect, self.bars)
                    }
                }
                p.restore(old);
                // The chrome lets the backdrop through: its pixels are marked for the present.
                if self.frost.key().is_some() && crate::frost::frosted(r) {
                    mdshared_ui::frost::mark(p.bmp, p.dev_rect(clip));
                }
            }
            if self.frost.key().is_some() {
                self.frost.areas.clear();
                for r in REGIONS {
                    if let Some(rect) = self.areas.region(r).filter(|_| crate::frost::frosted(r)) {
                        let d = p.dev_rect(rect);
                        let u = |v: i32| v.max(0) as usize;
                        self.frost.areas.push((u(d.0), u(d.1), u(d.2), u(d.3)));
                    }
                }
            }
            if draw_overlays {
                let mut c = Ctx {
                    p: &mut p,
                    pal: &pal,
                    hits: &mut self.overlay_hits,
                    hover,
                    pressed,
                };
                c.hits.clear();
                if let Some(d) = self.ui.dialog.as_mut() {
                    overlays::draw_dialog(
                        &mut c,
                        &self.ws,
                        &self.ui.notes,
                        d,
                        w,
                        h,
                        self.ui.dlg_hover_row,
                    );
                }
                if let Some(popup) = self.ui.popup.as_mut() {
                    let room = menu_room(self.areas.title, w, h);
                    // At rest (1) each is `draw_in`, pixel for pixel; the hover fill of a row
                    // fades in on the row the pointer or the keys reach (`draw_in_animated`).
                    self.anim.group(crate::motion::MENUS);
                    popup.draw(c.p, &pal, room, self.menu_t, menus_moving, &mut self.anim);
                    self.anim.ungroup();
                    menus_drawn = true;
                }
                let draw_bubble = |p: &mut Painter, b: &Bubble, t: f32| {
                    if t >= 1.0 {
                        b.draw(p, &pal);
                    } else {
                        b.draw_presence(p, &pal, t);
                    }
                };
                for (b, t) in &bubbles[..hints_before] {
                    draw_bubble(c.p, b, *t);
                }
                for (key, r, t) in &toasts {
                    let hover = (self.toast_hover)
                        .filter(|(k, _)| k == key)
                        .map(|(_, part)| part);
                    if *t >= 1.0 {
                        r.draw(c.p, &pal, hover);
                    } else {
                        r.draw_presence(c.p, &pal, *t, hover);
                    }
                }
                for (b, t) in &bubbles[hints_before..] {
                    draw_bubble(c.p, b, *t);
                }
                if let Some(l) = &card {
                    crate::preview::draw(l, c.p, &pal);
                }
                // Last, over everything.
                let window = Rect::new(0.0, 0.0, w, h);
                if let Some(p) = self.ui.palette.as_mut() {
                    let caret_on = self.ui.caret_on;
                    let t = self.palette_t;
                    if t >= 1.0 {
                        p.palette
                            .draw(c.p, &pal, window, crate::ui::TITLE_H, caret_on);
                    } else {
                        p.palette
                            .draw_presence(c.p, &pal, window, crate::ui::TITLE_H, caret_on, t);
                    }
                }
                if let Some(f) = self.ui.settings.as_mut() {
                    let t = self.settings_t;
                    #[cfg(test)]
                    {
                        self.settings_snapshot_pixels = 0;
                    }
                    if t <= 0.0 {
                        // Input still needs the card's geometry on its invisible first frame.
                        f.layout(c.p, window);
                    } else {
                        let bounds = (t < 1.0)
                            .then(|| mdshared_ui::overlay::dialog_bounds(f.layout(c.p, window)));
                        let id = crate::motion::SETTINGS;
                        let mut draw = |p: &mut Painter<'_>| {
                            self.anim.group(id);
                            f.draw_animated(p, &pal, window, self.ui.caret_on, &mut self.anim, id);
                            self.anim.ungroup();
                        };
                        if let Some(bounds) = bounds {
                            let _pixels = fade_settings(c.p, &pal, bounds, t, draw);
                            #[cfg(test)]
                            {
                                self.settings_snapshot_pixels = _pixels;
                            }
                        } else {
                            draw(c.p);
                        }
                    }
                    settings_drawn = true;
                }
                // The diagram view covers everything, so it is drawn after them all.
                if let Some(z) = self.ui.zoom.as_ref() {
                    crate::zoom::draw(&mut c, z, window);
                }
            } else if settings_only && let Some(f) = self.ui.settings.as_mut() {
                // Only the dialog moves, and only where something of it can: the page list (a
                // hover fill fading) and every row a setting changed while the group was in
                // flight (a switch's knob, a segment). The card is opaque there, so those parts,
                // short of its rounded corners, are drawn again alone, over what is there; the
                // rest is as it was. A card with a dropdown is drawn whole instead (see
                // `settings_only`).
                let card = f.rect();
                // The card's own corner radius (the shared `pages::CARD_RADIUS`, 10): a frame
                // that redraws the card alone keeps clear of its corners, which blend with the
                // window under them.
                let corner = mdshared_ui::settings::pages::CARD_RADIUS;
                let inner = Rect::new(card.x, card.y + corner, card.w, card.h - 2.0 * corner);
                let list = Rect::new(inner.x, inner.y, f.page_rect().x - inner.x, inner.h);
                let rows: Vec<Rect> = (self.settings_changed.iter())
                    .map(|id| meet(f.row_rect(*id), inner))
                    .filter(|r| r.w > 0.0 && r.h > 0.0)
                    .collect();
                let window = Rect::new(0.0, 0.0, w, h);
                let id = crate::motion::SETTINGS;
                for clip in std::iter::once(list).chain(rows) {
                    if clip.w <= 0.0 || clip.h <= 0.0 {
                        continue;
                    }
                    damage.push(p.dev_rect(clip));
                    let old = p.clip(clip);
                    self.anim.group(id);
                    f.draw_animated(&mut p, &pal, window, self.ui.caret_on, &mut self.anim, id);
                    self.anim.ungroup();
                    p.restore(old);
                    settings_drawn = true;
                }
            }
        }
        self.toast_placed = toasts;
        // A pane left undrawn keeps its chevrons: a folder clicked on a later frame turns from
        // where it was drawn, instead of being taken for new (and shown at rest).
        if !files_drawn {
            self.anim.keep_group(crate::motion::FILES);
        }
        // So does the title row on a frame that leaves it as it was.
        if !title_drawn {
            self.anim.keep_group(crate::motion::TITLE);
        }
        // So does a hover fill fading in an open menu.
        if !menus_drawn {
            self.anim.keep_group(crate::motion::MENUS);
        }
        // So does the settings dialog on a frame that leaves it as it was.
        if self.ui.settings.is_some() && !settings_drawn {
            self.anim.keep_group(crate::motion::SETTINGS);
        }
        // A partial draw trusted that only those rows of the page changed. If the page's frame
        // says otherwise (something else moved in between), the page is drawn whole next.
        if let Some((a, b)) = partial
            && !self.ws.frame_changed_within(a, b)
        {
            self.page_again = true;
            self.wants_frame = true;
        }
        // Painting may have settled a jump; that is already on screen.
        self.ws.take_dirty();
        self.drawn_overlays = DrawnOverlays::of(self);
        self.drawn_theme_choice = self.ws.theme_choice();
        self.theme_frame();
        self.full = false;
        times.compose = t1.elapsed().saturating_sub(times.paint);
        times.rows = damage.iter().map(|d| (d.3 - d.1).max(0) as u32).sum();
        (damage, times)
    }

    /// Selects the active file in the Files tree when it changes.
    fn follow_active_file(&mut self) {
        let active = self.ws.active_tab().map(|t| t.path().to_path_buf());
        if active == self.last_active {
            return;
        }
        self.last_active = active.clone();
        if let Some(path) = active
            && let Some(i) = self.ui.tree.reveal(&path)
        {
            let top = i as f32 * panes::ROW;
            let view = self.ui.panes.files_view;
            let s = &mut self.ui.panes.files_scroll;
            if view > 0.0 && (top < *s || top + panes::ROW > *s + view) {
                *s = (top - view / 3.0).max(0.0);
            }
        }
    }

    /// Gives the page's refinement one slice between events (the first layout only estimated the
    /// blocks off screen). True while there is more; once the page is refined this does nothing,
    /// so an idle window costs no CPU.
    /// Keeps the watcher on the folders the Files pane lists, so a file created, removed or renamed
    /// there shows without a refresh. A closed pane watches nothing.
    fn watch_tree(&mut self, files_changed: bool) {
        let Some(w) = self.watcher.as_mut() else {
            return;
        };
        // The folders the Files pane lists, while it is open or Find in folder is: a file made
        // or removed there changes what a search finds.
        let searching = self
            .ui
            .palette
            .as_ref()
            .is_some_and(|p| p.is_folder_search());
        let dirs = if self.ui.panes.files || searching {
            self.ui.tree.watched_dirs()
        } else {
            Vec::new()
        };
        // The folders the notes need are asked for only when the open files or the index changed
        // (`files_changed`), not on every pass.
        if dirs != self.tree_dirs || files_changed {
            let notes = self.ws.note_folders(WATCHED_NOTE_FOLDERS);
            let all: std::collections::BTreeSet<&Path> =
                dirs.iter().chain(&notes).map(PathBuf::as_path).collect();
            w.set_folders(all);
            self.tree_dirs = dirs;
        }
    }

    fn refine_slice(&mut self) -> bool {
        if self.first || !self.ws.refining() {
            return false;
        }
        let more = self.ws.refine(REFINE_SLICE);
        if !more && (self.trace || std::env::var_os("MDVIEW_STARTUP_TRACE").is_some()) {
            let images = self.ws.image_stats();
            eprintln!(
                "mdview: page refined after {:.1} ms ({} image decodes, {} engine jobs)",
                self.started.elapsed().as_secs_f64() * 1000.0,
                images.decodes,
                images.engine_jobs
            );
        }
        more
    }

    fn draw(&mut self) {
        let (mut damage, mut times) = self.compose();
        self.sync_snap();
        if std::mem::take(&mut self.expose) {
            damage = vec![(0, 0, self.screen.width as i32, self.screen.height as i32)];
        }
        let t = Instant::now();
        if !damage.is_empty() {
            times.copy = self.present(&damage);
        }
        times.present = t.elapsed().saturating_sub(times.copy);
        if self.trace && !damage.is_empty() {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            eprintln!(
                "mdview: frame layout {:.2} paint {:.2} compose {:.2} copy {:.2} present {:.2} ms, {} rows",
                ms(times.layout),
                ms(times.paint),
                ms(times.compose),
                ms(times.copy),
                ms(times.present),
                times.rows
            );
        }
        if self.steps.is_some() && !self.first && !self.ws.refining() {
            self.step_times.push(times);
        }
        let title = self.ws.title();
        if title != self.last_title {
            if let Some(w) = &self.window {
                w.set_title(&title);
            }
            self.last_title = title;
        }
        if self.first {
            self.first = false;
            stage(self.started, "first frame drawn and presented hidden");
            if let Some(w) = &self.window {
                w.set_visible(true);
                // Showing a window can raise it. A test run's window keeps the level it was
                // made with (`AlwaysOnBottom`): setting Normal first, to force the level again
                // (winit skips a level that has not changed), would raise it for a moment, so
                // a `--behind` window may show above the others once and is not sent down
                // afterwards. Nothing else of mdview's raises it.
            }
            stage(self.started, "window shown");
            // The first frame was presented to a hidden window, which shows nothing: send it
            // again now that there is a window to draw on.
            let whole = (0, 0, self.screen.width as i32, self.screen.height as i32);
            self.present(&[whole]);
            if std::env::var_os("MDVIEW_STARTUP_TRACE").is_some() || self.trace {
                let images = self.ws.image_stats();
                eprintln!(
                    "mdview: first frame after {:.1} ms ({} image decodes, {} engine jobs)",
                    self.started.elapsed().as_secs_f64() * 1000.0,
                    images.decodes,
                    images.engine_jobs
                );
            }
            #[cfg(windows)]
            if self.trace
                && let Some(w) = &self.window
            {
                eprintln!("mdview: {}", frame_report(w));
            }
            // After the first frame, never before it: the system's wish for less motion, and
            // the watch for its changes (a helper thread on Linux, a hidden window on Windows).
            self.read_motion();
            self.watch_motion();
        }
    }

    /// Reads the system's wish for less motion again: after the first frame, on focus, on a
    /// change of theme and when the watch says it changed.
    fn read_motion(&mut self) {
        if !self.still {
            // A test gives its own wish (`App::reduced`), so its frames do not depend on the
            // machine's "Animation effects" setting.
            #[cfg(test)]
            let reduced = self.reduced.unwrap_or_else(platform::motion_reduced);
            #[cfg(not(test))]
            let reduced = platform::motion_reduced();
            self.anim.set_system_reduced(reduced);
        }
        // The contrast theme is the settings dialog's alone. With the dialog closed nothing asks
        // the system: on Linux the read opens a D-Bus connection and may wait half a second,
        // which must never be on the window's thread (and the shared host treats it as off
        // there). The dialog asks when it opens and, while it is open, on these events.
        if self.ui.settings.is_none() {
            return;
        }
        let on = self.high_contrast();
        if let Some(f) = self.ui.settings.as_mut()
            && f.set_high_contrast(on)
        {
            self.modal_changed();
        }
    }

    /// Whether the system's contrast theme is on (never for a still run: a shot or a test
    /// draws the same everywhere). The settings dialog's highlights then change at once.
    pub(crate) fn high_contrast(&mut self) -> bool {
        #[cfg(test)]
        {
            self.contrast_reads += 1;
        }
        !self.still && self.contrast.unwrap_or_else(platform::system_high_contrast)
    }

    fn watch_motion(&mut self) {
        self.watch_motion_with(platform::watch_motion_reduced);
    }

    /// Starts `watch` with a wake that sends `Wake::Motion`, on a short-lived helper thread:
    /// on Windows the watch makes a hidden window on a thread of its own and waits up to 5 s
    /// for it, which must never be the window's own thread. A thread that cannot be started
    /// leaves the window unwatched; it still reads the setting on focus and theme changes.
    fn watch_motion_with(
        &mut self,
        watch: impl FnOnce(Box<dyn Fn() + Send + Sync>) + Send + 'static,
    ) {
        if self.still || self.motion_watched {
            return;
        }
        let Some(proxy) = self.proxy.clone() else {
            return;
        };
        self.motion_watched = true;
        let wake: Box<dyn Fn() + Send + Sync> = Box::new(move || {
            let _ = proxy.send_event(Wake::Motion);
        });
        let _ = std::thread::Builder::new()
            .name("mdview-motion-watch".into())
            .spawn(move || watch(wake));
    }

    /// Copies the damaged rows to the window and presents them. Returns the copy time.
    fn present(&mut self, damage: &[(i32, i32, i32, i32)]) -> Duration {
        let Some(surface) = self.surface.as_mut() else {
            return Duration::ZERO;
        };
        let (w, h) = (self.screen.width, self.screen.height);
        // The surface is the content plus the shadow's margin on every side (0 without one:
        // everything below then is as it always was).
        let m = self.shadow.as_ref().map_or(0, |s| s.margin());
        let (sw, sh) = (w + 2 * m, h + 2 * m);
        if surface
            .resize(NonZeroU32::new(sw).unwrap(), NonZeroU32::new(sh).unwrap())
            .is_err()
        {
            return Duration::ZERO;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return Duration::ZERO;
        };
        let t = Instant::now();
        // The back buffer holds the previous frame only when its age is 1. Age 0 is undefined
        // contents; on Wayland softbuffer swaps two buffers (age 2 in steady state) and a
        // resized buffer keeps its age, so any other age would present stale regions. On Windows
        // the age is only 0 or 1, so this changes nothing there.
        let age = buffer.age();
        let mut whole = age != 1;
        // The margin is painted when this buffer's one is stale (a new size, scale, focus or
        // margin: both buffers, one frame each); then the compositor gets the whole surface.
        let margin_painted = self
            .shadow
            .as_mut()
            .is_some_and(|s| s.paint_frame(&mut buffer, sw, sh, age));
        let clamp = |d: &(i32, i32, i32, i32)| {
            let x0 = d.0.clamp(0, w as i32) as usize;
            let x1 = d.2.clamp(0, w as i32) as usize;
            let y0 = d.1.clamp(0, h as i32) as usize;
            let y1 = d.3.clamp(0, h as i32) as usize;
            (x0, y0, x1, y1)
        };
        let stride = w as usize;
        let (surface_stride, m) = (sw as usize, m as usize);
        // Both are BGRX in memory (the content's alpha byte is always 255: the blit ignores it,
        // the client-drawn margin needs it). A content row lands `m` rows down and `m` columns in.
        let frost = &self.frost;
        let copy = |buffer: &mut [u32], (x0, y0, x1, y1): (usize, usize, usize, usize)| {
            let bytes: &mut [u8] = bytemuck::cast_slice_mut(buffer);
            for y in y0..y1 {
                let (a, b) = ((y * stride + x0) * 4, (y * stride + x1) * 4);
                let to = (((y + m) * surface_stride) + x0 + m) * 4;
                bytes[to..to + (b - a)].copy_from_slice(&self.screen.pixels[a..b]);
            }
            // A frosted chrome: the flat colour is taken out of its marked pixels, in the
            // window's copy only (the bitmap keeps what was drawn).
            if let Some(key) = frost.key() {
                for area in &frost.areas {
                    if let Some(r) = mdshared_ui::frost::overlap((x0, y0, x1, y1), *area) {
                        let r = (r.0 + m, r.1 + m, r.2 + m, r.3 + m);
                        mdshared_ui::frost::key_out(key, buffer, surface_stride, r);
                    }
                }
            }
        };
        whole |= margin_painted;
        let rects: Vec<softbuffer::Rect> = if whole {
            // Content: the whole bitmap when the buffer is stale, else only the damage (the
            // buffer holds the last frame); the margin only changes with `margin_painted`.
            if age != 1 {
                copy(&mut buffer, (0, 0, w as usize, h as usize));
            } else {
                for d in damage {
                    copy(&mut buffer, clamp(d));
                }
            }
            vec![softbuffer::Rect {
                x: 0,
                y: 0,
                width: NonZeroU32::new(sw).unwrap(),
                height: NonZeroU32::new(sh).unwrap(),
            }]
        } else {
            damage
                .iter()
                .filter_map(|d| {
                    let r = clamp(d);
                    copy(&mut buffer, r);
                    Some(softbuffer::Rect {
                        x: (r.0 + m) as u32,
                        y: (r.1 + m) as u32,
                        width: NonZeroU32::new((r.2 - r.0) as u32)?,
                        height: NonZeroU32::new((r.3 - r.1) as u32)?,
                    })
                })
                .collect()
        };
        // The rounded corners are cut out of the content just copied: only the corner squares the
        // copied rectangles touch are redone (all four after a whole copy, or when the margin was
        // painted again and the shadow under the corners changed with it). Nothing without
        // rounding.
        if let Some(s) = self.shadow.as_ref().filter(|s| s.rounds()) {
            let touched: Vec<_> = damage.iter().map(&clamp).collect();
            let all = age != 1 || margin_painted;
            s.paint_corners(
                &mut buffer,
                sw,
                sh,
                &self.screen.pixels,
                (!all).then_some(&touched[..]),
            );
        }
        let copied = t.elapsed();
        let _ = buffer.present_with_damage(&rects);
        copied
    }

    // ---- hit testing ---------------------------------------------------------------------------

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        // The diagram view covers the window; only its close button is a target.
        if self.ui.zoom.is_some() {
            return self
                .overlay_hits
                .iter()
                .rev()
                .find(|(_, r)| r.contains(x, y))
                .map(|(h, _)| *h);
        }
        // The palette and the settings dialog do their own hit testing.
        if self.ui.modal() {
            return None;
        }
        if self.ui.dialog.is_some() {
            return self
                .overlay_hits
                .iter()
                .rev()
                .find(|(_, r)| r.contains(x, y))
                .map(|(h, _)| *h);
        }
        for r in REGIONS {
            if let Some(h) = self.hits[r.index()]
                .iter()
                .rev()
                .find(|(_, rr)| rr.contains(x, y))
            {
                return Some(h.0);
            }
        }
        None
    }

    fn hit_rect(&self, hit: Hit) -> Option<Rect> {
        self.hits
            .iter()
            .chain(std::iter::once(&self.overlay_hits))
            .flat_map(|v| v.iter())
            .find(|(h, _)| *h == hit)
            .map(|(_, r)| *r)
    }

    /// Tells the system where the maximize button is, so Windows 11 shows the snap-layouts flyout
    /// over it; `None` while the title row's buttons are not there to be pressed: a dialog, the
    /// settings or the palette over it, a presentation, full screen. Runs after every composed
    /// frame, which every resize, maximize and scale change brings, and sends only a change.
    fn sync_snap(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let covered = self.ui.dialog.is_some()
            || self.ui.modal()
            || self.ui.zoom.is_some()
            || self.ui.present.is_some()
            || window.fullscreen().is_some();
        let rect = (!covered).then(|| chrome::max_button_rect(self.logical().0, self.maximized));
        if self.snap_sent != Some(rect) {
            self.snap_sent = Some(rect);
            mdshared_ui::snap::set_maximize_button_rect(&window, rect);
        }
    }

    fn edge_at(&self, x: f32, y: f32) -> Option<ResizeDirection> {
        // macOS resizes the window itself (`chrome::NATIVE_FRAME`).
        if self.maximized || self.window.is_none() || mdshared_ui::chrome::NATIVE_FRAME {
            return None;
        }
        self.resize_band(x, y)
    }

    /// The resize direction at the point for a restored window, without asking the window.
    ///
    /// The band is 8 px wide, and a vertical scrollbar at the window's right edge (the page with
    /// the Outline pane closed, or the Outline pane's list) has its thumb 3 to 11 px from that
    /// edge: the east band over such a track shrinks to the outermost [`SCROLLBAR_EDGE`] px, which
    /// the thumb never covers, so the bar can be grabbed and the edge still resizes. The corners
    /// keep their full band.
    fn resize_band(&self, x: f32, y: f32) -> Option<ResizeDirection> {
        let (w, h) = self.logical();
        let dir = mdshared_ui::window::edge_at(x, y, w, h);
        if dir == Some(ResizeDirection::East)
            && x < w - SCROLLBAR_EDGE
            && matches!(
                self.hit_at(x, y),
                Some(Hit::ScrollBar(Scroller::Page | Scroller::Pane(_)))
            )
        {
            return None;
        }
        dir
    }

    /// The page viewport (logical) and a logical point in it as device px.
    fn page_point(&self, x: f32, y: f32) -> (Rect, f32, f32) {
        let vr = page::viewport_bars(&self.ws, self.areas.page, self.bars);
        (vr, (x - vr.x) * self.scale, (y - vr.y) * self.scale)
    }

    /// Brings the shadow in line with the window's scale, focus and the margin in force (0 when
    /// maximized, fullscreen or tiled). Cheap: it returns at once when none of them changed, and
    /// does nothing without a shadow. `focused` is the new focus when the event says it, otherwise
    /// the window's own. A change of the look is drawn by the next `present` (the margin is
    /// repainted for two frames); a focus change redraws through its own handler.
    fn update_shadow(&mut self, focused: Option<bool>) {
        let mut changed = false;
        if let (Some(shadow), Some(w)) = (self.shadow.as_mut(), self.window.as_ref()) {
            let active = focused.unwrap_or_else(|| w.has_focus());
            changed = shadow.update(w, w.scale_factor(), active);
        }
        if changed {
            // The margin's look changed: a frame must reach the compositor even if the content
            // has nothing to redraw.
            self.expose = true;
            self.wants_frame = true;
        }
    }

    /// The content size inside a surface of `w` x `h` device px: the whole of it without a margin.
    pub(super) fn content_size(&self, w: u32, h: u32) -> (u32, u32) {
        let (w, h) = match &self.shadow {
            Some(s) => s.content_size(w, h),
            None => (w, h),
        };
        (w.max(1), h.max(1))
    }

    fn resized(&mut self, size: PhysicalSize<u32>) {
        if let Some(w) = &self.window {
            let max = w.is_maximized();
            if max != self.maximized && self.trace {
                eprintln!("mdview: maximized {max}: {}", {
                    #[cfg(windows)]
                    {
                        frame_report(w)
                    }
                    #[cfg(not(windows))]
                    {
                        String::new()
                    }
                });
            }
            self.maximized = max;
            self.update_shadow(None);
        }
        // The window reports the surface; the app lives in the content inside the margin
        // (the margin in force was just re-read by `update_shadow`).
        self.size = self.content_size(size.width, size.height);
        // A minimized window may not compose a frame to release a snapshot that no longer fits.
        if self
            .theme_fade
            .as_ref()
            .is_some_and(|under| under.bitmap_size() != self.size)
        {
            self.theme_fade = None;
        }
        self.size_save_due = Some(Instant::now() + SIZE_SAVE_DELAY);
        self.redraw();
    }

    fn set_cursor(&mut self, c: CursorIcon) {
        if c != self.cursor {
            self.cursor = c;
            if let Some(w) = &self.window {
                w.set_cursor(c);
            }
        }
    }
}

/// The part of the window a popup menu may use: all of it below the title row, so that the
/// caption buttons stay uncovered; a menu taller than this scrolls.
fn menu_room(title: Rect, w: f32, h: f32) -> Rect {
    let top = title.bottom();
    Rect::new(0.0, top, w, h - top)
}

/// Identities of the overlays in the framebuffer, not their hover/scroll/damage state. An
/// overlay can be closed in many ways between frames, including while opening a replacement.
#[derive(Default)]
struct DrawnOverlays {
    menu: Option<u64>,
    submenu: Vec<usize>,
    palette: Option<u64>,
    dialog: Option<u64>,
    settings: Option<u64>,
    dropdown: bool,
    tip: Option<Hit>,
    preview: Option<Instant>,
    hint: Option<u64>,
    zoom: bool,
    toasts: [Option<u64>; crate::motion::TOASTS_MAX],
}

impl DrawnOverlays {
    fn of(a: &App) -> Self {
        Self {
            menu: a.ui.popup.as_ref().map(|p| p.serial),
            submenu: a
                .ui
                .popup
                .as_ref()
                .map_or_else(Vec::new, |p| p.submenu_path().to_vec()),
            palette: a.ui.palette.as_ref().map(|_| a.palette_serial),
            dialog: a.ui.dialog.as_ref().map(|d| d.serial),
            settings: a.ui.settings.as_ref().map(|_| a.settings_serial),
            dropdown: Self::dropdown(a),
            tip: a.ui.tips.shown().map(|t| t.key),
            preview: a
                .ui
                .card
                .as_ref()
                .filter(|c| c.shown && c.content.is_some())
                .map(|c| c.due),
            hint: a.ui.link_hint.as_ref().map(sig),
            zoom: a.ui.zoom.is_some(),
            toasts: std::array::from_fn(|i| a.toast_frame.get(i).map(|(id, ..)| *id)),
        }
    }

    fn closed_in(&self, a: &App) -> bool {
        fn gone<T: PartialEq>(before: Option<T>, now: Option<T>) -> bool {
            before.is_some() && before != now
        }
        gone(self.menu, a.ui.popup.as_ref().map(|p| p.serial))
            || (!self.submenu.is_empty()
                && a.ui
                    .popup
                    .as_ref()
                    .is_none_or(|p| !p.submenu_path().starts_with(&self.submenu)))
            || gone(
                self.palette,
                a.ui.palette.as_ref().map(|_| a.palette_serial),
            )
            || gone(self.dialog, a.ui.dialog.as_ref().map(|d| d.serial))
            || gone(
                self.settings,
                a.ui.settings.as_ref().map(|_| a.settings_serial),
            )
            || (self.dropdown && !Self::dropdown(a))
            || gone(self.tip, a.ui.tips.shown().map(|t| t.key))
            || gone(
                self.preview,
                a.ui.card
                    .as_ref()
                    .filter(|c| c.shown && c.content.is_some())
                    .map(|c| c.due),
            )
            || gone(self.hint, a.ui.link_hint.as_ref().map(sig))
            || (self.zoom && a.ui.zoom.is_none())
            || self
                .toasts
                .iter()
                .flatten()
                .any(|id| !a.toast_frame.iter().any(|(now, ..)| now == id))
    }

    fn dropdown(a: &App) -> bool {
        a.ui.settings
            .as_ref()
            .is_some_and(|f| f.menu_rect().is_some())
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// Fade the combined dim and card without copying the whole window. Clip the form to the
/// card's paint bounds, including its shadow; blend the untouched surroundings in place.
fn fade_settings(
    p: &mut Painter<'_>,
    pal: &Palette,
    bounds: Rect,
    t: f32,
    draw: impl FnOnce(&mut Painter<'_>),
) -> usize {
    let under = p.snapshot(bounds);
    let saved_clip = p.clip(bounds);
    draw(p);
    p.restore(saved_clip);
    p.fade(&under, t);
    let (x0, y0, x1, y1) = under.rect();
    // Outside the shadow the only change is black at alpha a. Reducing that dim by the
    // ratio (1-a*t)/(1-a) would require undoing the rounded full dim. Instead, start with
    // the unchanged pixel and compute the same blend, including both of shared's roundings.
    // Match overlay::draw_backdrop, Painter::span and Snapshot's 8-bit mix at the shared pin.
    let remaining = 256 - if pal.dark { 115 } else { 71 };
    let t = (t * 256.0).round() as u32;
    let dim: [u8; 256] = std::array::from_fn(|v| {
        let v = v as u32;
        let fully_dimmed = (v * remaining) >> 8;
        ((v * (256 - t) + fully_dimmed * t + 128) >> 8) as u8
    });
    let stride = p.bmp.width as usize * 4;
    let dim_row = |bytes: &mut [u8]| {
        for px in bytes.as_chunks_mut::<4>().0 {
            for ch in &mut px[..3] {
                *ch = dim[*ch as usize];
            }
        }
    };
    for (y, row) in p.bmp.pixels.chunks_exact_mut(stride).enumerate() {
        if (y0 as usize..y1 as usize).contains(&y) {
            dim_row(&mut row[..x0 as usize * 4]);
            dim_row(&mut row[x1 as usize * 4..]);
        } else {
            dim_row(row);
        }
    }
    (x1 - x0) as usize * (y1 - y0) as usize
}

#[cfg(windows)]
fn hwnd(w: &Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// The dark title bar and the corner rounding (Windows 11 draws it; Windows 10 stays square).
#[cfg(windows)]
fn style(w: &Window, dark: bool, corners: Corners) {
    if let Some(h) = hwnd(w) {
        platform::style_window(h, dark);
        mdshared_ui::corners::set_window_corners(h, corners);
    }
}

/// Whether a saved window place still shows: its title row's first reachable point (60 px in,
/// 16 px down) must be on one of `monitors`, given as (x, y, width, height) in physical screen
/// px. A window saved on a monitor that is gone — unplugged, or rearranged so that its place is
/// on no screen — is not reachable.
fn position_reachable(x: i32, y: i32, monitors: &[(i32, i32, u32, u32)]) -> bool {
    monitors.iter().any(|&(mx, my, mw, mh)| {
        let (px, py) = (x + 60, y + 16);
        px >= mx && px < mx + mw as i32 && py >= my && py < my + mh as i32
    })
}

/// The place a saved window asks for: itself while its title row is on a monitor that is there,
/// and none otherwise, so the window is created without a position and the system places it —
/// inside the work area, where a taskbar cannot cover its title row. Shared's
/// `window_state::restore` would clamp into the work area too, but mdview's session keeps a
/// physical point and a logical size with no monitor identity or scale, so adopting it would
/// mean a new session format; see `docs/HANDOFF.md`.
fn saved_place(x: i32, y: i32, monitors: &[(i32, i32, u32, u32)]) -> Option<(i32, i32)> {
    position_reachable(x, y, monitors).then_some((x, y))
}

#[cfg(windows)]
fn frame_report(w: &Window) -> String {
    hwnd(w).map(platform::frame_report).unwrap_or_default()
}

impl ApplicationHandler<Wake> for App {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::ResumeTimeReached { .. })
            && self.library_exit_notice_until.is_some()
        {
            self.finish(event_loop);
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        stage(self.started, "resumed");
        let (w, h, max) = self.ws.window_size().unwrap_or((1280, 800, false));
        let mut attributes = Window::default_attributes()
            .with_title(self.ws.title())
            .with_decorations(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(w.max(520) as f64, h.max(360) as f64))
            .with_maximized(self.args.maximized(max));
        // A test run: shown without the focus and kept under every other window.
        if self.args.behind {
            attributes = attributes
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnBottom);
        }
        // Back where it was, if a screen still shows that place: the title row's left end has
        // to be on one, or the window could not be reached. A place on a monitor that is gone
        // asks for no position at all, so the system opens the window where it opens a new one
        // (inside the work area, clear of any taskbar).
        if let Some((x, y)) = self.ws.window_position() {
            let monitors: Vec<(i32, i32, u32, u32)> = event_loop
                .available_monitors()
                .map(|m| {
                    let (origin, size) = (m.position(), m.size());
                    (origin.x, origin.y, size.width, size.height)
                })
                .collect();
            if let Some((px, py)) = saved_place(x, y, &monitors) {
                attributes = attributes.with_position(PhysicalPosition::new(px, py));
            }
        }
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = attributes.with_undecorated_shadow(true);
        }
        // Transparent and grown by the margin only where the client-drawn shadow will be used
        // (not on Windows; on KDE only with rounded corners, which need the alpha channel): the
        // attributes come back unchanged elsewhere.
        let corners = Corners::from_setting(self.ws.corners());
        let attributes = mdshared_ui::shadow::Shadow::prepare_corners(
            attributes,
            mdshared_ui::shadow::Mode::from_env(),
            corners,
            event_loop,
        );
        // Linux: the Wayland app id, X11 class and window icon; a no-op on Windows.
        let attributes = mdshared_ui::window::identify(
            attributes,
            "mdview",
            Some(include_bytes!("../../../assets/mdview.png")),
        );
        let window = Rc::new(event_loop.create_window(attributes).expect("window"));
        mdshared_ui::window::created(&window);
        // macOS: the menu bar, with Quit as the Exit command (winit's ends the process at once).
        if let Some(p) = self.proxy.clone() {
            mdshared_ui::menu_bar::install("mdview", move |c| {
                let _ = p.send_event(Wake::Menu(c));
            });
        }
        stage(self.started, "window created");
        self.scale = window.scale_factor() as f32;
        self.maximized = window.is_maximized();
        self.shadow = mdshared_ui::shadow::Shadow::attach_corners(
            &window,
            mdshared_ui::shadow::Mode::from_env(),
            corners,
        );
        // The minimum is a content size whatever the route.
        let min = LogicalSize::new(520.0, 360.0);
        match &self.shadow {
            Some(s) => s.set_min_content_size(&window, min),
            None => window.set_min_inner_size(Some(min)),
        }
        let size = window.inner_size();
        self.size = self.content_size(size.width, size.height);
        #[cfg(windows)]
        style(&window, self.pal.dark, corners);
        let context = softbuffer::Context::new(window.clone()).expect("display");
        let mut surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
        // The client-drawn margin is transparent: Wayland buffers must carry alpha (the content
        // bitmap's alpha is always 255). A no-op elsewhere.
        if self.shadow.as_ref().is_some_and(|s| s.wants_alpha()) {
            surface.set_premultiplied_alpha(true);
        }
        self.surface = Some(surface);
        self.window = Some(window);
        self.present_window();
        stage(self.started, "surface");
        // The document has been read on its worker while the window was made; wait a little
        // more for it if it is not there yet.
        if self.ws.wait_loads(self.started + LOAD_WAIT) {
            stage(self.started, "document read and parsed");
        } else {
            stage(self.started, "document still being read");
        }
        self.draw();
        stage(self.started, "first draw returned");
        // `--scroll` in a window too, so a check can start with the page scrolled.
        if let Some(px) = self.args.scroll {
            self.ws.scroll_to(px * self.scale);
            self.redraw();
        }
        // `--line` and `--place`, for the launch that opened this window.
        if let Some(line) = self.args.line {
            self.ws.scroll_to_line(line);
            self.redraw();
        }
        if let Some(rect) = self.args.place {
            let file = self.args.files.first().cloned().unwrap_or_default();
            self.place(rect, (file, None));
        }
        self.started_by_editor();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, wake: Wake) {
        let library_progress = matches!(
            wake,
            Wake::LibraryWritten(_) | Wake::LibraryLogDrained | Wake::Library(_)
        );
        self.woken(wake);
        if self.exit && library_progress {
            self.finish(event_loop);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.request_exit();
                // Ended here, not in `about_to_wait`: the loop reads an exit asked for there only
                // after the next event, and a close that comes from the system alone (the
                // taskbar's "Close window") is followed by none, so the window stayed open.
                self.finish(event_loop);
            }
            WindowEvent::RedrawRequested => {
                self.wants_frame = false;
                if !std::mem::take(&mut self.requested) {
                    self.expose = true;
                }
                self.draw();
            }
            WindowEvent::Moved(position) => {
                // The restored window's place only: maximized and minimized windows report
                // where the system put them.
                if let Some(w) = &self.window
                    && !w.is_maximized()
                    && w.is_minimized() != Some(true)
                    && w.fullscreen().is_none()
                {
                    self.ws.set_window_position(position.x, position.y);
                }
            }
            WindowEvent::Resized(size) => self.resized(size),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                self.update_shadow(None);
                if let Some(w) = &self.window {
                    let s = w.inner_size();
                    self.size = self.content_size(s.width, s.height);
                }
                self.full = true;
                self.redraw();
            }
            WindowEvent::ThemeChanged(t) => {
                self.read_motion();
                self.system_dark = t == WinTheme::Dark;
                self.ws.set_system_dark(self.system_dark);
                self.full = true;
                self.redraw();
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                // Seen again: whatever changed while covered is drawn, and the animations start
                // again (`about_to_wait` follows this event and arms their timer).
                self.wants_frame |= !occluded;
            }
            WindowEvent::Focused(focused) => {
                self.update_shadow(Some(focused));
                self.focused = focused;
                // The backdrop shows only behind the window that has the keyboard.
                if self.ws.backdrop() != mdshared_app::backdrop::Backdrop::Off {
                    self.redraw();
                }
                if focused {
                    // The system's "animation effects" setting, read again: for the images here,
                    // and for the window's motion (as also after the first frame, on a theme
                    // change and when the watch wakes the window).
                    self.ws.set_system_animations(platform::shows_animations());
                    self.read_motion();
                }
                if focused && self.ui.tree.refresh() {
                    self.redraw();
                }
                if !focused {
                    self.ui.caret_on = true;
                    self.ui.tips.hide();
                    self.ui.card = None;
                    self.end_held();
                }
                self.redraw();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = Mods::from_winit(m.state());
                // Alt shows the underlined access keys of an open menu.
                if self.mods.alt
                    && let Some(p) = self.ui.popup.as_mut()
                    && !p.access
                {
                    p.show_access();
                    self.redraw();
                }
            }
            WindowEvent::CursorMoved {
                position: PhysicalPosition { x, y },
                ..
            } => {
                // Surface coordinates to content coordinates (the margin is 0 without the
                // client-drawn shadow): negative in the outer resize band.
                let (x, y) = match &self.shadow {
                    Some(s) => s.to_content(x, y),
                    None => (x, y),
                };
                self.pointer_moved(x as f32 / self.scale, y as f32 / self.scale);
            }
            WindowEvent::CursorLeft { .. } => {
                if self.ui.drag.is_none() {
                    self.ui.hover = None;
                    self.ui.tips.hide();
                    self.ui.card = None;
                    self.ui.link_hint = None;
                    self.redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (state, button) {
                // On a Mac, Control and a click is a right click (`Mods::control` is never set
                // elsewhere).
                (ElementState::Pressed, MouseButton::Left) if self.mods.control => {
                    self.control_click = true;
                    self.right_press();
                }
                (ElementState::Released, MouseButton::Left)
                    if std::mem::take(&mut self.control_click) => {}
                (ElementState::Pressed, MouseButton::Left) => self.left_press(),
                (ElementState::Released, MouseButton::Left) => self.left_release(),
                (ElementState::Pressed, MouseButton::Right) => self.right_press(),
                (ElementState::Pressed, MouseButton::Middle) => self.middle_press(),
                (ElementState::Pressed, MouseButton::Back) => self.travel(true),
                (ElementState::Pressed, MouseButton::Forward) => self.travel(false),
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            // A trackpad: a pinch zooms in steps; the smart-zoom tap (two fingers, twice) is the
            // actual size. winit reports both on macOS only.
            WindowEvent::PinchGesture { delta, phase, .. } => self.pinch(
                delta,
                matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled),
            ),
            WindowEvent::DoubleTapGesture { .. } => self.double_tap(),

            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                if matches!(event.logical_key, Key::Named(NamedKey::Alt)) {
                    return;
                }
                self.key(&event);
            }
            // Text an input method made: an accent typed with a dead key or chosen by holding a
            // key, or Chinese, Japanese or Korean input. Input methods are on only on macOS.
            WindowEvent::Ime(winit::event::Ime::Commit(text)) => self.ime_commit(&text),
            WindowEvent::Ime(winit::event::Ime::Preedit(text, cursor)) => {
                self.ime_preedit(text, cursor)
            }
            WindowEvent::Ime(winit::event::Ime::Enabled | winit::event::Ime::Disabled) => {
                self.ime_preedit(String::new(), None)
            }
            WindowEvent::DroppedFile(path) => self.dropped(path),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Focused time: the tab in front while the window has the focus.
        let showing = self.focused && !self.occluded;
        let now = Instant::now();
        self.ws.focus_tick(showing, now);
        if self.ready_to_exit(now) {
            self.finish(event_loop);
            return;
        }
        if self.steps.is_some() && !self.first && !self.exit {
            // The steps measure scrolling a refined page, as a reader who scrolls after the
            // first second sees it; refinement itself runs first, in its usual slices.
            if self.refine_slice() {
                event_loop.set_control_flow(ControlFlow::Poll);
                return;
            }
            self.step();
            if self.exit {
                return;
            }
            event_loop.set_control_flow(ControlFlow::Poll);
            return;
        }
        let files_changed = self.ws.take_watch_changed();
        if files_changed && let Some(w) = self.watcher.as_mut() {
            w.set_files(
                self.ws
                    .watched_paths()
                    .chain(self.ws.note_files(WATCHED_NOTES)),
            );
        }
        self.watch_tree(files_changed);
        // The tab the window was placed for is closed: the side-by-side arrangement is over.
        if self.tiling.is_some() && self.placed_tab_gone() {
            self.end_side_by_side(true);
        }
        // A tab the editor asked for is closed: its preview of it is over.
        self.tell_editor_closed();
        let refining = self.refine_slice();
        let next = self.timers(Instant::now());
        if refining {
            // More to measure: come straight back after any events that are waiting.
            event_loop.set_control_flow(ControlFlow::Poll);
            if let Some(w) = &self.window {
                self.requested = true;
                w.request_redraw();
            }
            return;
        }
        // A window that is fully covered is not drawn: the frame waits until it is seen again.
        // (The first frame is drawn whatever is reported: it is what shows the window.)
        if self.wants_frame && (!self.occluded || self.first) {
            self.wants_frame = false;
            if let Some(w) = &self.window {
                self.requested = true;
                w.request_redraw();
            }
        }
        event_loop.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}

/// Renders one state to a PNG without a window (`--shot`).
impl App {
    /// For a shot: the settings row of `--flip-setting` (turned with Space later) or of
    /// `--focus-setting` (left as it is) takes the keyboard, its page drawn at rest. Neither
    /// flag: nothing. Both together, or a row the open dialog does not have: why not.
    fn focus_shot_setting(&mut self) -> Result<(), String> {
        let id = match (self.args.flip_setting, self.args.focus_setting) {
            (None, None) => return Ok(()),
            (Some(_), Some(_)) => {
                return Err("--flip-setting and --focus-setting cannot go together".to_string());
            }
            (Some(id), None) | (None, Some(id)) => id,
        };
        if !(self.ui.settings.as_mut()).is_some_and(|f| f.focus_row(id)) {
            return Err(format!("no setting {id} to focus in the settings dialog"));
        }
        self.full = true;
        self.compose();
        Ok(())
    }
}

fn shot(mut app: App, path: &Path) -> i32 {
    let (lw, lh) = app.args.size.unwrap_or((1280, 800));
    app.scale = app.args.scale.unwrap_or_else(platform::system_scale);
    app.size = (
        (lw as f32 * app.scale).round() as u32,
        (lh as f32 * app.scale).round() as u32,
    );
    // Without an explicit starting theme, simulate the desktop in the opposite theme.
    // Do this before Settings builds its form, so the Theme row shows System throughout.
    if app.args.dark.is_none()
        && let Some(dark) = app.args.theme_flip
    {
        app.ws.set_theme_choice(ThemeChoice::System);
        app.ws.set_system_dark(!dark);
    }
    // A document mdedit has not saved, as its "Preview in mdview" would hand it over.
    if let Some(text) =
        (app.args.demo_untitled.as_deref()).and_then(|file| std::fs::read_to_string(file).ok())
    {
        (app.ws).document_text("mdedit-0-1", Some("Untitled 1"), Some(text), None, true);
    }
    if app.args.loading {
        app.ws.show_loading();
    }
    app.compose();
    if let Some(px) = app.args.scroll {
        app.ws.scroll_to(px * app.scale);
    }
    app.compose();
    let page = app.areas.page;
    match app.args.menu {
        Some(ShotMenu::Main) => app.open_popup(PopupKind::Main),
        Some(ShotMenu::MainKeys) => {
            app.open_popup(PopupKind::Main);
            if let Some(p) = app.ui.popup.as_mut() {
                p.show_access();
            }
        }
        Some(ShotMenu::MainEnd) => {
            app.open_popup(PopupKind::Main);
            if let Some(p) = app.ui.popup.as_mut() {
                p.root_mut().scroll_to_end();
            }
        }
        Some(ShotMenu::Recent) => app.open_popup(PopupKind::Recent),
        Some(ShotMenu::Cascade) => {
            app.open_popup(PopupKind::Main);
            app.compose();
            app.open_popup(PopupKind::Recent);
        }
        Some(ShotMenu::Tab) => {
            if let Some(r) = app.hit_rect(Hit::Tab(0)) {
                app.ui.mouse = (r.x + 30.0, r.cy());
                app.right_press();
            }
        }
        Some(ShotMenu::Page) => {
            app.ui.mouse = (page.x + page.w * 0.3, page.y + 160.0);
            app.right_press();
        }
        Some(ShotMenu::Library) => app.library_groups_for_shot(),
        Some(ShotMenu::NotesSort) => app.notes_sort_for_shot(),
        Some(ShotMenu::Find) => {
            if let Some(r) = app.hit_rect(Hit::Find) {
                app.ui.mouse = (r.x + 60.0, r.cy());
                app.right_press();
            }
        }
        None => {}
    }
    if app.args.menu_contrast
        && let Some(popup) = app.ui.popup.as_mut()
    {
        popup.set_high_contrast(true);
        popup.root_mut().step(true);
    }
    // A menu part of the way into its fade-in: its first frame, then the frames' time moved on.
    if let Some(ms) = app.args.menu_hover_at
        && app.ui.popup.is_some()
    {
        let start = start_moving(&mut app);
        frames_until(&mut app, start, 160);
        if let Some(menu) = app.ui.popup.as_ref().map(Popup::root)
            && let Some(i) = menu.items.iter().position(|item| item.enabled)
        {
            let row = menu.row_rect(i);
            let now = app.frame_clock.unwrap_or(start);
            app.pointer_moved_at(row.x + 24.0, row.cy(), now);
            app.compose();
            frames_until(&mut app, now, ms);
        }
    } else if let Some(ms) = app.args.menu_at
        && app.ui.popup.is_some()
    {
        let start = start_moving(&mut app);
        frames_until(&mut app, start, ms);
    }
    match app.args.dialog {
        Some(ShotDialog::About) => app.open_dialog(DialogKind::About),
        Some(ShotDialog::Shortcuts) => app.open_dialog(DialogKind::Shortcuts),
        Some(ShotDialog::Recent) => app.open_dialog(DialogKind::Recent),
        Some(ShotDialog::Edit) => app.open_dialog(DialogKind::AllowEdit),
        Some(ShotDialog::AddLibrary) => app.library_add_for_shot(),
        Some(ShotDialog::Settings) => {
            app.open_settings();
            if let Some(name) = app.args.settings_section.clone()
                && !app.show_settings_section(&name)
            {
                eprintln!("mdview: no settings page {name}");
            }
        }
        None => {}
    }
    if let Some(n) = app.args.outline_focus {
        app.compose();
        app.ui.outline_focus = Some(n);
        app.reveal_focused_outline();
    }
    if let Some(query) = app.args.palette.clone() {
        app.open_palette(&query);
    }
    if let Some(query) = app.args.folder_search.clone() {
        app.open_folder_search();
        if let Some(p) = app.ui.palette.as_mut() {
            p.palette.set_query(&query);
            p.sync(&app.ws);
            // A shot has no event loop to hand the results over: wait for the search to end.
            while p.folder_running() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                p.poll_folder();
            }
            p.poll_folder();
        }
    }
    // A note of the library held between the pane's rows (the Manual sort): the drop line
    // where it would land and the held row's ghost, with the pointer where it was left.
    if let Some(title) = app.args.notes_drag.clone() {
        app.compose();
        app.notes_drag_for_shot(&title);
        app.compose();
    }
    if app.args.notes_closing {
        app.request_exit();
    }
    // `--field-menu`: the edit menu of the box that has the keys (the palette's, or the list of
    // slides'), opened by Shift+F10 as a person would, on the box as last drawn.
    if app.args.field_menu {
        app.compose();
        app.mods = Mods {
            shift: true,
            ..Mods::default()
        };
        app.key_named(KeyName::F(10), None);
        app.mods = Mods::default();
    }
    // A notice bar or a palette part of the way into its own entrance: the clock must start
    // before its first frame, since a still frame would put it in place at once.
    let has_bar = app.ws.update_bar().is_some()
        || app.ws.crash_report().is_some()
        || app.ws.stale_offer() > 0;
    let hover = app.args.hover_close;
    let early = if app.ui.palette.is_some() || has_bar || hover {
        app.args.motion_at.map(|ms| {
            if has_bar {
                restart_bars(&mut app);
            }
            let start = start_moving(&mut app);
            // The pointer on the Close button after the clock has started, so its fill begins
            // at `start` and the shot has it part way in rather than finished.
            if hover && let Some(r) = app.hit_rect(Hit::WinClose) {
                let (x, y) = (r.cx(), r.cy());
                app.pointer_moved(x, y);
                app.compose();
            }
            (start, ms)
        })
    } else {
        None
    };
    // The zoom view (a diagram or a picture of the page), at the size and place the
    // arguments ask for.
    if app.args.zoom_diagram.is_some() || app.args.zoom_picture.is_some() {
        if let Some(n) = app.args.zoom_diagram
            && !app.open_zoom_nth(n)
        {
            eprintln!("mdview: could not render diagram {n}");
            return 2;
        }
        if let Some(n) = app.args.zoom_picture {
            let Some(picture) = app.ws.nth_picture_hit(n) else {
                eprintln!("mdview: could not find picture {n}");
                return 2;
            };
            app.open_picture(picture);
            if app.ui.zoom.is_none() {
                eprintln!("mdview: could not load picture {n}");
                return 2;
            }
        }
        let area = app.zoom_area();
        if let Some(view) = app.ui.zoom.as_mut() {
            if let Some(level) = app.args.zoom_level {
                view.zoom_to(area, level, (area.cx(), area.cy()));
            }
            if let Some(pan) = app.args.zoom_pan {
                view.pan = pan;
                view.clamp(area);
            }
        }
        app.compose();
    }
    // A dialog or a palette just opened is drawn at rest. The Settings dialog with `--motion-at`
    // is the exception when its entrance is the motion shot. For a theme flip the dialog should
    // already be fully open in the old frame that the crossfade starts from.
    let settings_entrance = app.args.dialog == Some(ShotDialog::Settings)
        && app.args.motion_at.is_some()
        && app.args.theme_flip.is_none();
    if (app.ui.dialog.is_some() || app.ui.popup.is_some() || app.ui.modal()) && !settings_entrance {
        app.compose();
    }
    if let Some((x, y)) = app.args.hover {
        app.pointer_moved(x, y);
        // A control that shows only under the pointer (the code block's copy button) is on screen
        // after the first frame: the pointer is over it from then on.
        if app.args.copied || app.ui.hover == Some(Hit::Page) {
            app.compose();
            if app.hit_at(x, y) != app.ui.hover {
                app.pointer_moved(x, y);
            }
        }
        if app.args.copied {
            app.compose();
            let vr = page::viewport(&app.ws, app.areas.page);
            if let Some(spot) = crate::codebtn::spot(&mut app.ws, &app.ui, vr, app.scale) {
                app.ui.copied = Some((spot.start, Instant::now() + crate::codebtn::COPIED_FOR));
            }
        }
        // The tip waiting under `--hover` shows now (with `--motion-at`, as the motion starts).
        if app.args.motion_at.is_none() {
            app.ui.tips.tick(Instant::now() + Duration::from_secs(3600));
        }
        app.show_card_now();
        if let Some(p) = app.ui.popup.as_mut() {
            p.pointer(x, y, Instant::now());
        }
    }
    // What a shot sets moving: what is on screen now is at rest, then the change comes and
    // the frames of its motion run up to `--motion-at` (without it the change is at rest).
    let toasts = app.args.toasts.clone();
    let (last_toast, earlier) = match toasts.split_last() {
        Some((last, earlier)) => (Some(last), earlier),
        None => (None, &[][..]),
    };
    // Confirmations, so that they stack.
    for text in earlier {
        app.ws.confirm(text);
        app.compose();
    }
    // The row to turn (or only to focus) is focused first, its page drawn at rest.
    let flip = app.args.flip_setting;
    if let Err(why) = app.focus_shot_setting() {
        eprintln!("mdview: {why}");
        return 2;
    }
    let moving = early.or_else(|| app.args.motion_at.map(|ms| (start_moving(&mut app), ms)));
    if let Some(text) = last_toast {
        let file = || PathBuf::from(text);
        match app.args.toast_kind.as_deref() {
            Some("done") => app.ws.confirm_done(text),
            Some("warn") => app.ws.warn(text),
            Some("export") => app
                .ws
                .set_status_action(text, NoteAction::ShowInFolder(file())),
            Some("library") => app.ws.set_status_action(text, NoteAction::Open(file())),
            _ => app.ws.confirm(text),
        }
    }
    if flip.is_some() {
        app.key_named(KeyName::Space, None);
    }
    // A theme change, made after the clock has started and the frame before it is drawn, so the
    // frames of its crossfade are the ones shot.
    if let Some(dark) = app.args.theme_flip {
        if app.args.dark.is_none() {
            app.ws.set_system_dark(dark);
        } else {
            app.ws.set_theme_choice(match dark {
                true => ThemeChoice::Dark,
                false => ThemeChoice::Light,
            });
        }
    }
    // The tip under `--hover` shows now (with `--motion-at`, as the motion starts). A shot of a
    // title-row hover is no tip: a window shows none after a few ms on the button, and one ticked
    // into view would be a half-faded bubble no window has.
    if app.args.hover.is_some() && moving.is_some() {
        app.ui.tips.tick(Instant::now() + Duration::from_secs(3600));
    }
    if let Some(name) = app.args.turn.clone() {
        match (app.ui.tree.rows().iter()).position(|r| r.is_dir && r.depth == 0 && r.name == name) {
            Some(i) => {
                app.ui.tree.toggle(i);
            }
            None => {
                eprintln!("mdview: no folder {name} in the Files pane");
                return 2;
            }
        }
    }
    if let Some((start, ms)) = moving {
        frames_until(&mut app, start, ms);
    }
    // `--hover-close` without a motion: the pointer rests on the button, drawn at once.
    if app.args.hover_close
        && app.args.motion_at.is_none()
        && let Some(r) = app.hit_rect(Hit::WinClose)
    {
        let (x, y) = (r.cx(), r.cy());
        app.pointer_moved(x, y);
    }
    app.full = true;
    app.compose();
    // `--frame`: the window as the client-drawn margin puts it on screen.
    let framed = app
        .args
        .frame
        .map(|c| frame_of(&app.screen, c, app.scale as f64, app.pal.dark));
    match framed.as_ref().unwrap_or(&app.screen).write_png(path) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("mdview: could not write {}: {e}", path.display());
            1
        }
    }
}

/// Whether the page of `f` shown has a choice the shared form draws as a dropdown: more than
/// three options, or a row `Item::dropdown()` forced to one whatever its count (its flag is
/// private, so the laid-out control says: a segmented row has segment rects and a dropdown has
/// none). Its menu reaches out of the card, so a frame that redraws the card alone could leave it
/// behind; the shared form does not say whether one is open. Before the form's first layout
/// nothing is segmented yet, so the answer is yes and the whole window is drawn: only slower.
fn has_dropdown(f: &mdshared_ui::settings::pages::Form) -> bool {
    let Some(page) = f.pages().get(f.page()) else {
        return false;
    };
    (page.items.iter()).any(|it| match it.row() {
        mdshared_ui::settings::Row::Choice { options, .. } => {
            options.len() > 3
                || it
                    .row()
                    .id()
                    .is_none_or(|id| f.segment_rect(id, 0).w <= 0.0)
        }
        _ => false,
    })
}

/// What two rectangles share (empty, zero wide or high, when nothing).
fn meet(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (r, bottom) = (a.right().min(b.right()), a.bottom().min(b.bottom()));
    Rect::new(x, y, (r - x).max(0.0), (bottom - y).max(0.0))
}

/// Where a toast whose place at rest is `rest` stands `lift` logical px above it: moved by a
/// whole number of device pixels at `scale`, so its text stays on the grid it has at rest.
fn toast_y(rest: f32, lift: f32, scale: f32) -> f32 {
    rest - (lift * scale).round() / scale
}

/// How far above the page's bottom a toast stands: the toolkit's room under a toast
/// (`Bubble::toast`, `Toast::place`), private there.
const TOAST_BOTTOM: f32 = 28.0;

/// A toast as the window shows it: the toolkit's `overlay::Toast` (its text, and a glyph or a
/// link), and what its link does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Note {
    pub toast: Toast,
    pub action: Option<NoteAction>,
    /// Text alone: placed and drawn exactly as `Bubble::toast` is.
    plain: bool,
}

impl Note {
    fn of(s: &StatusLine) -> Note {
        let mut toast = Toast::new(s.text.clone());
        if let Some(g) = s.glyph {
            toast = toast.glyph(g);
        }
        if let Some(a) = &s.action {
            toast = toast.action(a.label());
        }
        Note {
            toast,
            action: s.action.clone(),
            plain: s.glyph.is_none() && s.action.is_none(),
        }
    }

    /// The toast placed at the bottom centre of `page`, `lift` logical px above its place at
    /// rest, moved by whole device pixels (`toast_y`).
    fn place(&self, p: &mut Painter, page: Rect, lift: f32, scale: f32) -> RichToast {
        let (cx, w) = (page.cx(), page.w - 32.0);
        let rest = page.bottom() - TOAST_BOTTOM;
        if self.plain {
            // Text alone draws from its card's rectangle only, so it moves as a bubble did.
            let mut r = self.toast.place(p, cx, rest, w);
            r.rect.y = toast_y(r.rect.y, lift, scale);
            return r;
        }
        let up = (lift * scale).round() / scale;
        self.toast.place(p, cx, rest - up, w)
    }
}

/// A shot from here on moves, as a window does, on a clock set by hand: the frame drawn now is
/// the start. Returns the start.
/// Starts the notice bars' entrance again: a shot of one mid-slide needs the clock to start
/// before their first frame, which a still run has already drawn in place.
fn restart_bars(app: &mut App) {
    for key in ["update", "crash", "stale"] {
        app.anim.forget(("bar", key));
    }
}

/// Starts a moving shot's clock and draws its first frame.
fn start_moving(app: &mut App) -> Instant {
    app.still = false;
    app.forced_motion = true;
    let start = Instant::now();
    app.frame_clock = Some(start);
    app.compose();
    start
}

/// Draws a moving shot's frames up to `ms` after `start`, in frames of 16 ms, as a window draws
/// them: one step longer than the animator's 50 ms would be taken for a stall and cut short. It
/// stops once nothing moves, so no number of milliseconds, however large, makes a long loop or
/// overflows the clock.
fn frames_until(app: &mut App, start: Instant, ms: u64) {
    let end = Duration::from_millis(ms);
    let mut at = Duration::ZERO;
    loop {
        // The frame that starts the motion asks for the next one; the change made since the
        // last frame is drawn first.
        if at > Duration::ZERO && app.anim_due.is_none() {
            break;
        }
        at = (at + Duration::from_millis(16)).min(end);
        app.frame_clock = Some(start.checked_add(at).unwrap_or(start));
        let (damage, times) = app.compose();
        // `MDVIEW_TRACE`: what each frame of the motion costs, as a window's trace says it
        // (without the copy to the window and its present, which a shot does not make).
        if app.trace {
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            eprintln!(
                "mdview: motion frame at {} ms: layout {:.2} paint {:.2} compose {:.2} ms, {} rows in {} rects",
                at.as_millis(),
                ms(times.layout),
                ms(times.paint),
                ms(times.compose),
                times.rows,
                damage.len()
            );
        }
        if at >= end {
            break;
        }
    }
}

/// What `--frame` renders: `content` with the shadow margin and `corners`, composited over a flat
/// backdrop (a mid grey, lighter for a dark window so its shadow shows), by the same code the
/// client-drawn window uses (`shadow::Frame`). The picture is larger than the content by the margin.
fn frame_of(content: &Bitmap, corners: Corners, scale: f64, dark: bool) -> Bitmap {
    let frame = mdshared_ui::shadow::Frame::with_radius(scale, true, corners.px(scale));
    let backdrop = if dark {
        [0x5a, 0x5a, 0x5f]
    } else {
        [0xc8, 0xc8, 0xcd]
    };
    let (width, height, pixels) =
        frame.preview(&content.pixels, content.width, content.height, backdrop);
    Bitmap {
        width,
        height,
        pixels,
    }
}

/// `MDVIEW_STARTUP_TRACE`: prints how long after launch each stage of startup finished.
fn stage(started: Instant, what: &str) {
    if std::env::var_os("MDVIEW_STARTUP_TRACE").is_some() {
        eprintln!(
            "mdview: {:7.1} ms  {what}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// `--check-update`: looks for a newer version as the application would and prints the answer.
fn check_update() -> i32 {
    let current = updater::current_version();
    eprintln!("mdview {current}; manifest {}", updater::manifest_url());
    match updater::check(&updater::fetch) {
        Ok(Some(offer)) => {
            eprintln!("mdview {} is available", offer.version);
            eprintln!("  {}", offer.app.url);
            if let Some(engine) = &offer.engine {
                eprintln!("  {}", engine.url);
            }
            0
        }
        Ok(None) => {
            eprintln!("nothing newer");
            0
        }
        Err(e) => {
            eprintln!("could not look: {e}");
            1
        }
    }
}

/// What the folder step of [`run`] decided: see [`admit`].
enum Admission {
    /// Another window took the files: this launch exits at once.
    Handed,
    /// The window runs, with the folder's lock when it could be taken (a folder that cannot be
    /// written has none) and with its session, or without one.
    Run {
        lock: Option<std::fs::File>,
        session: Option<PathBuf>,
        note: Option<String>,
    },
}

/// Claims the settings folder for `args` when the launch has a session, hands the files to a
/// window already holding it only when [`Args::folder`] says it may, and takes the session away
/// when the folder is busy. `claim` is `folder_lock::claim`, and a test gives its own so it can
/// see what the decision was.
fn admit(
    args: &Args,
    session: Option<PathBuf>,
    claim: impl FnOnce(&Path, Box<dyn FnMut() -> bool>, Duration) -> mdshared_app::folder_lock::Claim,
) -> Admission {
    use mdshared_app::folder_lock;
    let Some(settings) = session.clone().filter(|_| args.shot.is_none()) else {
        return Admission::Run {
            lock: None,
            session,
            note: None,
        };
    };
    let folder = args.folder();
    if folder.hand_over {
        // Started by a restart: the window that started it is still closing; wait it out, or the
        // hand-over below would go to it and leave no window.
        mdshared_app::relaunch::wait_for_predecessor(std::env::args().skip(1), &settings);
    }
    let forward: Box<dyn FnMut() -> bool> = if folder.hand_over {
        let requests = args.requests();
        let files = args.files.clone();
        let settings = settings.clone();
        Box::new(move || {
            if requests.is_empty() {
                mdview::single::forward(&settings, &files)
            } else {
                (requests.iter()).all(|r| mdview::single::forward_request(&settings, r))
            }
        })
    } else {
        // Never hands over: a hand-over would raise the window that took it, and a `--behind`
        // run must not bring any window forward.
        Box::new(|| false)
    };
    match claim(&settings, forward, folder.wait) {
        folder_lock::Claim::Own(lock) => Admission::Run {
            lock,
            session: Some(settings),
            note: None,
        },
        folder_lock::Claim::Handed => Admission::Handed,
        folder_lock::Claim::Busy => Admission::Run {
            lock: None,
            session: None,
            note: Some(folder_lock::busy_note("mdview")),
        },
    }
}

pub fn run() -> i32 {
    let started = Instant::now();
    let args = Args::parse(std::env::args().skip(1));
    if args.check_update {
        return check_update();
    }
    if args.install_update {
        return mdshared_app::updater::install_and_restart_guarded(&updater::APP, &updater::fetch);
    }
    let explicit = std::env::var_os("MDVIEW_SETTINGS").map(PathBuf::from);
    // A shot never touches the user's session; it may use a scratch one named by MDVIEW_SETTINGS.
    let session = match (args.no_session, args.shot.is_some()) {
        (true, _) => None,
        (false, true) => explicit,
        (false, false) => explicit.or_else(mdview::session::default_settings_path),
    };
    // Held while the window runs: this launch has the settings folder
    // (mdshared_app::folder_lock, shared with mdedit).
    // A `--behind` run is its own instance: it claims the folder but never hands its files to an
    // mdview already running (whose window would be raised), and a busy folder leaves it without
    // a session, so it writes neither the port file nor the session (`Args::folder`, `admit`).
    let admission = admit(&args, session, mdshared_app::folder_lock::claim);
    let (mut session, _folder_lock, mut no_session_note) = match admission {
        Admission::Handed => return 0,
        Admission::Run {
            lock,
            session,
            note,
        } => (session, lock, note),
    };
    // A live update is for a window that shows the file already: with none, there is nothing to do.
    if args.follow && args.shot.is_none() {
        return 0;
    }
    stage(started, "single-instance check");
    // A session that cannot be read is left as it is: the window runs without it.
    let saved = match session
        .as_deref()
        .map(mdview::session::Session::read_patiently)
    {
        Some(Err(e)) => {
            session = None;
            no_session_note = Some(mdshared_app::folder_lock::unreadable_note(&e));
            mdview::session::Session::default()
        }
        Some(Ok(s)) => s,
        None => mdview::session::Session::default(),
    };
    // A window reads its files on a worker; a shot reads them in-line, with no loop to wake.
    let mut ws = match args.shot {
        None => Workspace::from_session_in_background(saved, session.clone()),
        Some(_) => Workspace::from_session(saved, session.clone()),
    };
    if let Some(note) = &no_session_note {
        eprintln!("mdview: {note}");
        ws.set_status(note);
    }
    stage(
        started,
        "workspace (session; a window's file read starts on a worker)",
    );
    let mut app = App::new(args, ws, session);
    app.started = started;
    app.setup();
    stage(started, "app setup");
    app.look_for_crash();
    if let Some(path) = app.args.shot.clone() {
        return shot(app, &path);
    }
    // Linux AppImage: the launcher entry and icon; does nothing elsewhere.
    mdshared_ui::desktop_entry::ensure(mdshared_ui::desktop_entry::Spec {
        name: "mdview",
        display_name: "mdview",
        comment: "Markdown viewer",
        icon_png: include_bytes!("../../../assets/mdview.png"),
        mime_types: mdshared_ui::desktop_entry::VIEWER_MIME_TYPES,
        categories: &["Utility", "Viewer", "Office"],
    });
    let event_loop = match EventLoop::<Wake>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("mdview: no event loop: {e}");
            return 1;
        }
    };
    stage(started, "event loop");
    let proxy = event_loop.create_proxy();
    // macOS hands a running bundle its files as an event, also the files it was launched with.
    let p = proxy.clone();
    mdshared_ui::open_documents::on_open(move |paths| {
        let _ = p.send_event(Wake::Open(paths));
    });
    if app.args.listens()
        && let Some(settings) = &app.session
    {
        let p = proxy.clone();
        app.incoming = mdview::single::listen_requests_waking(settings, move || {
            let _ = p.send_event(Wake::Instance);
        });
    }
    let p = proxy.clone();
    app.watcher = FileWatcher::new(move || {
        let _ = p.send_event(Wake::Files);
    });
    stage(started, "listener and file watcher");
    app.ws.set_subpixel(crate::platform::subpixel_order());
    let p = proxy.clone();
    app.ws.set_remote_wake(move || {
        let _ = p.send_event(Wake::Images);
    });
    let p = proxy.clone();
    app.ws.set_notes_wake(move || {
        let _ = p.send_event(Wake::Notes);
    });
    let p = proxy.clone();
    app.ui.notes.set_times_wake(move || {
        let _ = p.send_event(Wake::LibraryTimes);
    });
    let p = proxy.clone();
    app.ws.set_note_events(move |event| {
        let _ = p.send_event(Wake::Note(event));
    });
    let p = proxy.clone();
    app.ws.set_load_wake(move || {
        let _ = p.send_event(Wake::Loaded);
    });
    // Animated images play only in a window: `--shot` renders above never get here.
    let p = proxy.clone();
    app.ws.set_system_animations(platform::shows_animations());
    app.ws.set_animation_wake(move || {
        let _ = p.send_event(Wake::Animation);
    });
    let p = proxy.clone();
    app.ui.previews.set_wake(move || {
        let _ = p.send_event(Wake::Preview);
    });
    app.loop_ready(LoopProxy::Loop(proxy));
    app.updates_at_launch();
    stage(started, "ready to run");
    let _ = event_loop.run_app(&mut app);
    // A restart starts the new version last, with the window and the engine gone and the session
    // written. The new process waits for this one to end before it looks for a running instance.
    let restart = app.restart.take();
    drop(app);
    if let Some(target) = restart
        && let Err(e) = mdshared_app::relaunch::spawn(&target)
    {
        eprintln!("mdview: could not start {}: {e}", target.display());
    }
    0
}
