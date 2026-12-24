//! The Notes face and "Add this file to the notes library…", driven through the real handlers
//! on a scratch library (never the owner's: the folder is a made-up one under the temp dir).

use super::tests::app;
use super::*;
use crate::notes::Notes;
use mdshared_app::library::tree::Kind;
use mdview::commands::CommandId;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mdview-lib-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

// Tabs and open events use resolved paths. Keep the fixture spelling at the app's inputs so
// these tests still exercise a short Windows TEMP or macOS's /var alias.
fn opened_file_is(opened: &Path, fixture: &Path) -> bool {
    mdshared_app::paths::same_path(opened, &mdview::files::canonical_or_absolute(fixture))
}

/// A library of two groups with three notes, one of them gone, and a file outside it.
fn library(name: &str, groups: usize) -> (PathBuf, PathBuf, PathBuf) {
    let root = scratch(name);
    let lib = root.join("library");
    std::fs::create_dir_all(lib.join("Personal")).unwrap();
    std::fs::write(lib.join("Personal/Budget.md"), "# Budget\n").unwrap();
    std::fs::write(
        lib.join("Personal.md"),
        "# Personal\n\n## Money\n\n- [Budget](<Personal/Budget.md>)\n- [Gone](<Personal/Gone.md>)\n",
    )
    .unwrap();
    if groups > 1 {
        std::fs::write(lib.join("Work.md"), "# Work\n").unwrap();
    }
    let outside = root.join("Outside.md");
    std::fs::write(&outside, "# Outside\n\nNot in the library.\n").unwrap();
    (root, lib, outside)
}

fn app_with(lib: &Path, files: &[&str]) -> App {
    let mut a = app(files);
    a.ui.notes = Notes::new(Some(lib.to_path_buf()));
    a.ws.set_library_offered(true);
    a.compose();
    a
}

fn app_with_async_times(
    lib: &Path,
) -> (
    App,
    std::sync::mpsc::Receiver<Wake>,
    std::sync::mpsc::Receiver<Wake>,
) {
    let mut a = app_with(lib, &[]);
    let (app_tx, app_rx) = std::sync::mpsc::channel();
    let (times_tx, times_rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(app_tx.clone()));
    a.ws.set_note_events(move |event| {
        let _ = app_tx.send(Wake::Note(event));
    });
    let times_proxy = LoopProxy::Test(times_tx);
    a.ui.notes.set_times_wake(move || {
        times_proxy.send_event(Wake::LibraryTimes);
    });
    (a, app_rx, times_rx)
}

fn receive_wake(rx: &std::sync::mpsc::Receiver<Wake>) -> Wake {
    rx.recv_timeout(Duration::from_secs(5))
        .expect("the worker did not wake the window")
}

fn click(a: &mut App, hit: Hit) {
    let r = a
        .hit_rect(hit)
        .unwrap_or_else(|| panic!("{hit:?} is not on screen"));
    a.pointer_moved(r.cx(), r.cy());
    a.left_press();
    a.left_release();
    a.ui.last_press = None;
    a.compose();
}

fn row_of(a: &App, label: &str) -> usize {
    a.ui.notes
        .rows
        .iter()
        .position(|r| r.label == label)
        .unwrap_or_else(|| panic!("no row {label}"))
}

fn status(a: &App) -> String {
    a.ws.status(Instant::now()).unwrap_or_default().to_string()
}

#[test]
fn the_head_offers_the_notes_face_only_with_a_library_and_the_switch_swaps_the_faces() {
    let (_, lib, _) = library("switch", 1);
    let mut none = app(&["linked.md"]);
    assert!(
        none.hit_rect(Hit::PaneFace(1)).is_none(),
        "no library, no switch"
    );
    let mut a = app_with(&lib, &["linked.md"]);
    assert!(a.hit_rect(Hit::PaneFace(1)).is_some());
    assert!(
        a.hit_rect(Hit::FilesFolder).is_some(),
        "the files face first"
    );
    click(&mut a, Hit::PaneFace(1));
    assert!(a.ui.notes.on);
    assert!(a.hit_rect(Hit::NotesRefresh).is_some());
    assert!(a.hit_rect(Hit::FilesFolder).is_none());
    assert!(
        a.hit_rect(Hit::NotesRow(0)).is_some(),
        "the library is listed"
    );
    click(&mut a, Hit::PaneFace(0));
    assert!(!a.ui.notes.on && a.hit_rect(Hit::FilesFolder).is_some());
    none.compose();
}

#[test]
fn a_click_opens_a_note_and_folds_a_group_and_a_missing_note_says_so() {
    let (_, lib, _) = library("click", 1);
    let mut a = app_with(&lib, &["linked.md"]);
    click(&mut a, Hit::PaneFace(1));
    let tabs = a.ws.tab_count();
    // A section folds and unfolds.
    let money = row_of(&a, "Money");
    let before = a.ui.notes.rows.len();
    click(&mut a, Hit::NotesRow(money));
    assert_eq!(a.ui.notes.rows.len(), before - 2);
    click(&mut a, Hit::NotesRow(money));
    assert_eq!(a.ui.notes.rows.len(), before);
    // A note opens in a tab.
    let budget = row_of(&a, "Budget");
    click(&mut a, Hit::NotesRow(budget));
    assert_eq!(a.ws.tab_count(), tabs + 1);
    assert!(
        a.ws.active_tab()
            .is_some_and(|t| t.path().ends_with("Budget.md"))
    );
    // A note whose file is gone opens nothing and says why.
    let gone = row_of(&a, "Gone");
    assert!(matches!(
        a.ui.notes.rows[gone].kind,
        Kind::Note { missing: true, .. }
    ));
    click(&mut a, Hit::NotesRow(gone));
    assert_eq!(a.ws.tab_count(), tabs + 1);
    assert_eq!(status(&a), crate::notes::MISSING);
}

#[test]
fn refresh_reads_the_library_again() {
    let (_, lib, _) = library("refresh", 1);
    let mut a = app_with(&lib, &["linked.md"]);
    click(&mut a, Hit::PaneFace(1));
    assert!(a.ui.notes.rows.iter().all(|r| r.label != "Later"));
    std::fs::write(lib.join("Later.md"), "# Later\n").unwrap();
    assert!(
        a.ui.notes.rows.iter().all(|r| r.label != "Later"),
        "nothing watches"
    );
    click(&mut a, Hit::NotesRefresh);
    assert!(a.ui.notes.rows.iter().any(|r| r.label == "Later"));
}

#[test]
fn add_this_file_asks_the_first_time_then_writes_and_does_not_ask_again() {
    let (root, lib, outside) = library("add", 1);
    let second = root.join("Second.md");
    std::fs::write(&second, "# Second\n").unwrap();
    let mut a = app_with(&lib, &[]);
    a.ws.open(&outside).unwrap();
    a.compose();
    a.command(CommandId::LibraryAdd);
    a.compose();
    // The question first; nothing is written until it is answered.
    assert!(matches!(
        a.ui.dialog.as_ref().map(|d| d.kind),
        Some(DialogKind::AddToLibrary)
    ));
    let before = std::fs::read_to_string(lib.join("Personal.md")).unwrap();
    click(&mut a, Hit::DlgButton(0));
    assert!(a.ui.dialog.is_none() && a.ui.notes.pending.is_none());
    assert_eq!(
        std::fs::read_to_string(lib.join("Personal.md")).unwrap(),
        before
    );
    assert!(!a.ws.library_ok(), "a refusal is not a yes");
    // Yes: the line is added to the group's file, and the note itself is untouched.
    a.command(CommandId::LibraryAdd);
    a.compose();
    click(&mut a, Hit::DlgButton(1));
    let after = std::fs::read_to_string(lib.join("Personal.md")).unwrap();
    assert!(after.contains("Outside"), "{after}");
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "# Outside\n\nNot in the library.\n"
    );
    assert!(status(&a).contains("is in Personal now"), "{}", status(&a));
    assert!(a.ws.library_ok());
    // Its toast's "Open" opens the group's file in a tab.
    let group = lib.join("Personal.md");
    assert_eq!(
        a.ws.status_line().and_then(|s| s.action.clone()),
        Some(crate::workspace::NoteAction::Open(group.clone()))
    );
    a.compose();
    let link = a.toast_placed[0].1.action.expect("the toast's link");
    a.pointer_moved(link.cx(), link.cy());
    a.left_press();
    a.left_release();
    a.compose();
    assert!(
        a.ws.active_tab()
            .is_some_and(|t| opened_file_is(t.path(), &group)),
        "the group's file is open"
    );
    a.ws.open(&outside).unwrap();
    a.compose();
    // It is listed now: adding it again says so and writes nothing.
    a.command(CommandId::LibraryAdd);
    a.compose();
    assert!(
        status(&a).contains("already in the notes library"),
        "{}",
        status(&a)
    );
    assert_eq!(
        std::fs::read_to_string(lib.join("Personal.md")).unwrap(),
        after
    );
    // The next file goes in with no question.
    a.ws.open(&second).unwrap();
    a.compose();
    a.command(CommandId::LibraryAdd);
    a.compose();
    assert!(a.ui.dialog.is_none(), "asked only the first time");
    assert!(
        std::fs::read_to_string(lib.join("Personal.md"))
            .unwrap()
            .contains("Second")
    );
}

#[test]
fn with_two_groups_the_reader_picks_one_from_a_menu() {
    let (_, lib, outside) = library("groups", 2);
    let mut a = app_with(&lib, &[]);
    a.ws.open(&outside).unwrap();
    a.compose();
    a.command(CommandId::LibraryAdd);
    a.compose();
    assert_eq!(a.ui.popup_kind(), Some(PopupKind::Library));
    assert!(a.ui.dialog.is_none());
    let items: Vec<_> =
        a.ui.popup
            .as_ref()
            .unwrap()
            .root()
            .items
            .iter()
            .map(|i| i.id.clone())
            .collect();
    assert_eq!(items, vec![Act::LibraryPut(0), Act::LibraryPut(1)]);
    // The second group is Work.md.
    a.act(Act::LibraryPut(1));
    a.ui.popup = None;
    a.compose();
    click(&mut a, Hit::DlgButton(1));
    assert!(
        std::fs::read_to_string(lib.join("Work.md"))
            .unwrap()
            .contains("Outside")
    );
    assert!(
        !std::fs::read_to_string(lib.join("Personal.md"))
            .unwrap()
            .contains("Outside")
    );
}

#[test]
fn a_run_with_no_library_is_told_so_and_writes_nothing() {
    let (_, lib, outside) = library("refuse", 1);
    let mut none = app(&[]);
    none.ws.open(&outside).unwrap();
    none.compose();
    none.command(CommandId::LibraryAdd);
    assert_eq!(status(&none), crate::notes::NO_LIBRARY);
    assert!(none.ui.dialog.is_none());
    let before = std::fs::read_to_string(lib.join("Personal.md")).unwrap();
    assert_eq!(
        std::fs::read_to_string(lib.join("Personal.md")).unwrap(),
        before
    );
}

#[test]
fn a_document_mdedit_has_not_saved_is_told_to_be_saved_first() {
    use super::tests::{DOC, live_app, shown};
    let (mut a, _, _) = live_app("library-untitled");
    a.handed_over(vec![shown(DOC, "# Never saved\n\nBody.\n", Some(1))]);
    a.compose();
    assert!(a.ws.active_tab().is_some_and(|t| t.is_untitled()));
    a.command(CommandId::LibraryAdd);
    a.compose();
    assert_eq!(status(&a), crate::notes::NEEDS_FILE);
    assert!(a.ui.dialog.is_none() && a.ui.notes.pending.is_none());
}

#[test]
fn the_tab_menu_and_the_palette_list_the_command_only_with_a_library() {
    let (_, lib, _) = library("menus", 1);
    let none = app(&["linked.md"]);
    let items = crate::overlays::tab_menu(&none.ws, 0, none.ui.notes.available, 0.0, 0.0).items;
    assert!(
        !items
            .iter()
            .any(|i| i.id == Act::TabCmd(CommandId::LibraryAdd, 0))
    );
    let a = app_with(&lib, &["linked.md"]);
    let items = crate::overlays::tab_menu(&a.ws, 0, a.ui.notes.available, 0.0, 0.0).items;
    assert!(
        items
            .iter()
            .any(|i| i.id == Act::TabCmd(CommandId::LibraryAdd, 0))
    );
    let listed = |a: &App| {
        crate::palette::PaletteState::open(&a.ws, Some(&a.ui.notes), ">notes library")
            .palette
            .listed_ids()
            .len()
    };
    assert_eq!(listed(&none), 0);
    assert_eq!(listed(&a), 1);
}

fn palette_targets(a: &App) -> Vec<crate::palette::Target> {
    let p = a.ui.palette.as_ref().expect("the palette is open");
    p.palette
        .listed_ids()
        .into_iter()
        .filter_map(|id| p.target(id).cloned())
        .collect()
}

#[test]
fn the_palette_lists_the_library_notes_by_title_and_opens_the_one_chosen() {
    use super::tests::type_text;
    use crate::palette::Target;
    let (_, lib, _) = library("palette", 1);
    let mut a = app_with(&lib, &[]);
    a.command(CommandId::CommandPalette);
    a.compose();
    // The box empty: every note of the library is listed, by its title.
    let all = palette_targets(&a);
    let budget = lib.join("Personal/Budget.md");
    assert!(
        all.iter().any(|t| *t == Target::Note(budget.clone())),
        "{all:?}"
    );
    assert!(
        all.iter()
            .any(|t| *t == Target::Note(lib.join("Personal/Gone.md")))
    );
    // Typing a title leads to it, and Enter opens the note in a tab.
    let tabs = a.ws.tab_count();
    type_text(&mut a, "budget");
    assert_eq!(
        palette_targets(&a).first(),
        Some(&Target::Note(budget.clone()))
    );
    a.key_named(KeyName::Enter, None);
    a.compose();
    assert!(a.ui.palette.is_none());
    assert_eq!(a.ws.tab_count(), tabs + 1);
    assert!(
        a.ws.active_tab()
            .is_some_and(|t| t.path().ends_with("Budget.md"))
    );
    // The note is open now, so the library does not list it a second time.
    a.command(CommandId::CommandPalette);
    a.compose();
    type_text(&mut a, "budget");
    assert!(
        !palette_targets(&a)
            .iter()
            .any(|t| matches!(t, Target::Note(_))),
        "{:?}",
        palette_targets(&a)
    );
}

/// The palette follows the sort the library is in, as the pane's rows do: with the groups'
/// order in `library.ini` (Kappa before Zeta), its notes come first there too.
#[test]
fn the_palette_lists_the_notes_in_the_order_the_library_is_shown_in() {
    use crate::palette::Target;
    let root = scratch("palette-order");
    let lib = root.join("library");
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
    // The groups dragged the other way round: Kappa (zzz.md) first, Zeta (aaa.md) second.
    std::fs::write(
        lib.join("library.ini"),
        "[library]\nsort=manual\ngroup=zzz.md\ngroup=aaa.md\n",
    )
    .unwrap();
    let mut a = app_with(&lib, &[]);
    a.command(CommandId::CommandPalette);
    a.compose();
    let notes: Vec<_> = palette_targets(&a)
        .into_iter()
        .filter_map(|t| match t {
            Target::Note(p) => Some(p),
            _ => None,
        })
        .collect();
    let at = |p: &Path| {
        notes
            .iter()
            .position(|n| n.ends_with(p))
            .unwrap_or_else(|| panic!("{p:?} not listed: {notes:?}"))
    };
    // Kappa's note is listed before Zeta's, as the library is shown in its pane.
    let mu = Path::new("m").join("Mu.md");
    let beta = Path::new("a").join("Beta.md");
    assert!(at(&mu) < at(&beta), "{notes:?}");
    assert!(
        at(&beta) < at(&Path::new("a").join("Alpha.md")),
        "{notes:?}"
    );
}

/// Search results keep the group's name: a note in the palette carries its section in the
/// hint ("Money"), whatever the pane shows at the row's end.
#[test]
fn the_palette_keeps_the_group_name_in_a_notes_hint() {
    let (_, lib, _) = library("palette-hint", 1);
    let mut a = app_with(&lib, &[]);
    a.command(CommandId::CommandPalette);
    a.compose();
    let notes = a.ui.palette.as_ref().unwrap().listed_notes();
    let budget = notes
        .iter()
        .find(|(t, _)| t == "Budget")
        .expect("the library's note is listed");
    assert_eq!(budget.1, "Money");
}

/// A tab open of a note the library lists goes in the library's log of opens (`opened.ini`,
/// shared with mdedit), and the window refreshes its times on the worker's success wake.
/// The note opened
/// here is the *second* one as written, so only the open time can put it first.
#[test]
fn an_open_of_a_listed_note_is_written_to_the_librarys_log() {
    use std::sync::mpsc::channel;
    let root = scratch("opened");
    let lib = root.join("library");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(
        lib.join("aaa.md"),
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n",
    )
    .unwrap();
    std::fs::create_dir_all(lib.join("a")).unwrap();
    std::fs::write(lib.join("a/Beta.md"), "# Beta\n").unwrap();
    std::fs::write(lib.join("a/Alpha.md"), "# Alpha\n").unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let alpha = lib.join("a/Alpha.md");
    let (tx, rx) = channel();
    a.ws.set_note_events(move |e| {
        if let crate::workspace::NoteEvent::Opened(p) = e {
            let _ = tx.send(p);
        }
    });
    a.ws.open(&alpha).unwrap();
    let opened = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the open is told");
    assert!(opened_file_is(&opened, &alpha), "{opened:?}");
    // The window keeps it in its times: in Last opened the note opened is first, ahead of the
    // one never opened (which the manual order would have kept first).
    let (log_tx, log_rx) = channel();
    a.proxy = Some(LoopProxy::Test(log_tx));
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(opened)));
    a.woken(log_rx.recv_timeout(Duration::from_secs(5)).unwrap());
    a.ui.notes
        .choose_sort(mdshared_app::library::order::Sort::Opened)
        .unwrap();
    let at = |a: &App, label: &str| {
        a.ui.notes
            .rows
            .iter()
            .position(|r| r.label == label)
            .unwrap_or_else(|| panic!("no row {label}"))
    };
    assert!(
        at(&a, "Alpha note") < at(&a, "Beta note"),
        "{:?}",
        a.ui.notes.rows
    );
    // The log in the library's folder has the note, as the path is written (forward slashes,
    // under the folder).
    let ini = lib.join("opened.ini");
    let text = std::fs::read_to_string(ini).unwrap();
    assert!(text.contains("a/Alpha.md"), "{text}");
    assert!(text.contains("[opened]"), "{text}");
    let _ = root;
}

/// The log's file is not the library apps' own: the open is not logged, the file is left
/// byte for byte, and the status strip says so (the toolkit's F17; the worker's refusal
/// comes back as `Wake::LibraryLog` through the loop's proxy — the test's channel, as a
/// window's loop has its proxy). With the wake undone — the worker's `let _` of before —
/// nothing reaches the strip and the test fails on the receiver.
#[test]
fn a_foreign_opened_ini_is_left_as_it_is_and_the_strip_says_so() {
    use std::sync::mpsc::channel;
    let (root, lib, _) = library("opened-foreign", 1);
    let foreign = "someone else's file\n";
    std::fs::write(lib.join("opened.ini"), foreign).unwrap();
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = channel();
    a.proxy = Some(LoopProxy::Test(tx));
    click(&mut a, Hit::PaneFace(1));
    // A tab open of a listed note asks its worker to write the log, which refuses it.
    let budget = lib.join("Personal/Budget.md");
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(budget)));
    let why = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the worker told the window");
    a.woken(why);
    assert_eq!(
        status(&a),
        "The open was not logged: opened.ini was not written by mdview or mdedit, so it \
         was left as it is."
    );
    assert_eq!(
        std::fs::read_to_string(lib.join("opened.ini")).unwrap(),
        foreign,
        "not replaced"
    );
    let _ = root;
}

#[test]
fn a_refused_open_log_does_not_change_the_last_opened_sort() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("open-refused-sort");
    std::fs::write(lib.join("opened.ini"), "someone else's file\n").unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx.clone()));
    a.ws.set_note_events(move |event| {
        let _ = tx.send(Wake::Note(event));
    });
    let alpha = row_of(&a, "Alpha note");
    click(&mut a, Hit::NotesRow(alpha));
    a.woken(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    a.woken(rx.recv_timeout(Duration::from_secs(5)).unwrap());
    assert!(status(&a).contains("The open was not logged"));
    a.notes_choose_sort(Sort::Opened);
    a.woken(receive_wake(&rx));
    assert!(row_of(&a, "Beta note") < row_of(&a, "Alpha note"));
}

#[test]
fn a_logged_open_reorders_the_current_last_opened_rows() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("open-resort");
    let (mut a, logs, times) = app_with_async_times(&lib);
    click(&mut a, Hit::PaneFace(1));
    a.woken(receive_wake(&times));
    a.notes_choose_sort(Sort::Opened);
    a.woken(receive_wake(&logs));
    a.compose();
    assert!(row_of(&a, "Beta note") < row_of(&a, "Alpha note"));

    let alpha = row_of(&a, "Alpha note");
    click(&mut a, Hit::NotesRow(alpha));
    let opened = receive_wake(&logs);
    assert!(matches!(opened, Wake::Note(_)));
    a.woken(opened);
    let logged = receive_wake(&logs);
    assert!(matches!(logged, Wake::LibraryLogged(_)));
    a.woken(logged);
    assert!(row_of(&a, "Beta note") < row_of(&a, "Alpha note"));
    let updated = receive_wake(&times);
    assert!(matches!(updated, Wake::LibraryTimes));
    a.woken(updated);
    assert!(
        std::fs::read_to_string(lib.join("opened.ini"))
            .unwrap()
            .contains("a/Alpha.md")
    );
    assert!(
        row_of(&a, "Alpha note") < row_of(&a, "Beta note"),
        "the logged open did not move the row"
    );
}

#[test]
fn a_pressed_notes_row_is_cancelled_when_a_logged_open_reorders_it() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("pressed-note-reordered");
    let (mut a, logs, times) = app_with_async_times(&lib);
    click(&mut a, Hit::PaneFace(1));
    a.woken(receive_wake(&times));
    a.notes_choose_sort(Sort::Opened);
    a.woken(receive_wake(&logs));
    a.compose();

    let beta = row_of(&a, "Beta note");
    let row = a.hit_rect(Hit::NotesRow(beta)).unwrap();
    a.pointer_moved(row.cx(), row.cy());
    a.left_press();
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(
        lib.join("a/Alpha.md"),
    )));
    let logged = receive_wake(&logs);
    assert!(matches!(logged, Wake::LibraryLogged(_)));
    a.woken(logged);
    a.woken(receive_wake(&times));
    a.compose();
    assert_eq!(row_of(&a, "Alpha note"), beta);
    assert_eq!(a.hit_at(row.cx(), row.cy()), Some(Hit::NotesRow(beta)));

    a.left_release();
    assert_eq!(
        a.ws.tab_count(),
        0,
        "the release opened the replacement row"
    );
}

#[test]
fn a_rebuilt_note_cannot_be_pressed_through_the_old_frame() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("note-before-repaint");
    let (mut a, logs, times) = app_with_async_times(&lib);
    click(&mut a, Hit::PaneFace(1));
    a.woken(receive_wake(&times));
    a.notes_choose_sort(Sort::Opened);
    a.woken(receive_wake(&logs));
    a.compose();
    let beta = row_of(&a, "Beta note");
    let row = a.hit_rect(Hit::NotesRow(beta)).unwrap();

    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(
        lib.join("a/Alpha.md"),
    )));
    a.woken(receive_wake(&logs));
    a.woken(receive_wake(&times));
    assert_eq!(row_of(&a, "Alpha note"), beta);
    // The hit rectangles still describe the frame that shows Beta at this position.
    a.pointer_moved(row.cx(), row.cy());
    a.left_press();
    assert!(
        a.notes_press_stamp.is_none(),
        "the stale-frame guard accepted the press"
    );
    a.left_release();
    assert_eq!(
        a.ws.tab_count(),
        0,
        "the stale frame opened the replacement row"
    );
}

#[test]
fn rapid_logged_opens_share_one_followup_times_scan() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("open-log-burst");
    let (mut a, logs, times) = app_with_async_times(&lib);
    click(&mut a, Hit::PaneFace(1));
    a.notes_choose_sort(Sort::Opened);
    a.woken(receive_wake(&logs));
    let original = receive_wake(&times);
    assert_eq!(a.ui.notes.times_reads_started, 1);

    for note in ["a/Alpha.md", "m/Mu.md"] {
        a.ws.open(&lib.join(note)).unwrap();
        let opened = receive_wake(&logs);
        assert!(matches!(opened, Wake::Note(_)));
        a.woken(opened);
        let logged = receive_wake(&logs);
        assert!(matches!(logged, Wake::LibraryLogged(_)));
        a.woken(logged);
    }
    assert_eq!(
        a.ui.notes.times_reads_started, 1,
        "an open started a scan before the pending read was consumed"
    );

    let alpha = lib.join("a/Alpha.md");
    let now = std::time::SystemTime::now();
    assert!(a.ui.notes.age(&alpha, now).is_none());
    a.woken(original);
    assert!(
        a.ui.notes.age(&alpha, now).is_some(),
        "the completed scan's ages were discarded"
    );
    assert_eq!(
        a.ui.notes.times_reads_started, 2,
        "one follow-up scan covers both writes"
    );
    assert!(row_of(&a, "Beta note") < row_of(&a, "Alpha note"));
    let updated = receive_wake(&times);
    assert!(matches!(updated, Wake::LibraryTimes));
    a.woken(updated);
    assert!(row_of(&a, "Alpha note") < row_of(&a, "Beta note"));
    assert_eq!(a.ui.notes.times_reads_started, 2);
    let log = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    assert!(
        log.contains("a/Alpha.md") && log.contains("m/Mu.md"),
        "{log}"
    );
}

#[test]
fn an_age_refresh_before_repaint_does_not_block_a_note_click() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("age-click");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    a.notes_choose_sort(Sort::Opened);
    a.compose();
    let alpha = row_of(&a, "Alpha note");
    a.woken(Wake::Note(crate::workspace::NoteEvent::Saved(
        lib.join("a/Alpha.md"),
    )));
    click(&mut a, Hit::NotesRow(alpha));
    assert!(
        a.ws.active_tab()
            .is_some_and(|tab| tab.path().ends_with("Alpha.md"))
    );
}

#[test]
fn an_age_refresh_during_a_manual_drag_does_not_block_the_drop() {
    let (_, lib) = drag_library("age-drop");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let alpha = row_of(&a, "Alpha note");
    let row = a.hit_rect(Hit::NotesRow(alpha)).unwrap();
    a.pointer_moved(row.cx(), row.cy());
    a.left_press();
    a.pointer_moved(row.cx(), row.cy() + 50.0);
    assert!(a.ui.notes_drag.is_dragging());
    a.woken(Wake::Note(crate::workspace::NoteEvent::Saved(
        lib.join("a/Alpha.md"),
    )));
    a.compose();
    a.left_release();
    assert!(
        std::fs::read_to_string(lib.join("zzz.md"))
            .unwrap()
            .contains("a/Alpha.md")
    );
}

#[test]
fn identical_log_refusals_stay_as_two_toasts() {
    let mut a = app(&[]);
    for _ in 0..2 {
        a.woken(Wake::LibraryLog("The open could not be logged".into()));
    }
    a.compose();
    assert_eq!(a.toasts.current().count(), 2);
}

#[test]
fn two_library_refusals_received_before_a_frame_are_both_shown() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("two-refusals");
    std::fs::write(lib.join("library.ini"), "foreign sort\n").unwrap();
    std::fs::write(lib.join("opened.ini"), "foreign log\n").unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    a.notes_choose_sort(Sort::Opened);
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(
        lib.join("a/Alpha.md"),
    )));
    a.woken(receive_wake(&rx));
    a.woken(receive_wake(&rx));
    a.compose();
    assert_eq!(a.toasts.current().count(), 2, "one refusal hid the other");
}

#[test]
fn a_refused_log_worker_start_is_reported_and_does_not_change_the_sort() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("open-thread-refused");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    super::library::REFUSE_OPEN_LOG_START.with(|refuse| refuse.set(true));
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(
        lib.join("a/Alpha.md"),
    )));
    assert!(
        status(&a).contains("test refused the thread"),
        "{}",
        status(&a)
    );
    assert!(!lib.join("opened.ini").exists());
    a.notes_choose_sort(Sort::Opened);
    assert!(row_of(&a, "Beta note") < row_of(&a, "Alpha note"));
}

/// A file the library does not list is recorded nowhere: the window's handler writes no log
/// and keeps no time for it (only notes go in the log).
#[test]
fn an_open_of_a_file_the_library_does_not_list_writes_nothing() {
    let (root, lib, outside) = library("opened-other", 1);
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    a.ws.open(&outside).unwrap();
    a.compose();
    let event = crate::workspace::NoteEvent::Opened(outside.clone());
    a.woken(Wake::Note(event));
    a.compose();
    assert!(!lib.join("opened.ini").exists(), "no log was written");
    // The file is open in a tab, and the pane's rows are the library's, none of it.
    assert!(
        !a.ui.notes.rows.iter().any(|r| r.label.contains("Outside")),
        "the unlisted file is not a row: {:?}",
        a.ui.notes.rows
    );
    let _ = root;
}

/// The notes' times are read on their thread: the face is drawn at once with no ages (the
/// written order, every sort stable on it), and the rows follow the times when the wake
/// brings them — no polling, the one wake.
#[test]
fn the_times_arrive_after_the_first_draw_and_the_rows_follow_them() {
    use std::sync::mpsc::channel;
    let (_, lib) = drag_library("times-arrive");
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = channel();
    a.ui.notes.set_times_wake(move || _ = tx.send(()));
    // Mu made just now, Beta an hour ago, Alpha two hours ago (times set before the read, so
    // it sees them): under a sort by change, Mu first, then Beta, then Alpha.
    let now = std::time::SystemTime::now();
    let back = |path: &std::path::Path, secs: u64| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(now - std::time::Duration::from_secs(secs)),
            )
            .unwrap();
    };
    back(&lib.join("m/Mu.md"), 5);
    back(&lib.join("a/Beta.md"), 3600);
    back(&lib.join("a/Alpha.md"), 7200);
    click(&mut a, Hit::PaneFace(1));
    a.compose();
    let beta = lib.join("a/Beta.md");
    assert!(
        a.ui.notes.age(&beta, now).is_none(),
        "the first draw has no times yet"
    );
    // No times yet: even a sort by time keeps the written order (every sort is stable on it).
    a.ui.notes
        .choose_sort(mdshared_app::library::order::Sort::Changed)
        .unwrap();
    let written: Vec<String> =
        a.ui.notes
            .rows
            .iter()
            .filter(|r| r.kind != Kind::Group)
            .map(|r| r.label.clone())
            .collect();
    assert_eq!(written, ["Beta note", "Alpha note", "Mu note"]);
    // The read lands on its thread: one wake, the ages are what was read, and the rows go
    // by them — Mu, made last, first.
    rx.recv_timeout(Duration::from_secs(10))
        .expect("the times wake");
    a.woken(Wake::LibraryTimes);
    a.compose();
    assert_eq!(
        a.ui.notes.age(&beta, now),
        Some("1 h".to_string()),
        "the ages are what was read"
    );
    let sorted: Vec<String> =
        a.ui.notes
            .rows
            .iter()
            .filter(|r| r.kind != Kind::Group)
            .map(|r| r.label.clone())
            .collect();
    assert_eq!(sorted, ["Mu note", "Beta note", "Alpha note"]);
}

/// A library of one group with two notes, the second named so the drags below can move it, and
/// another group to drag into.
fn drag_library(name: &str) -> (PathBuf, PathBuf) {
    let root = scratch(name);
    let lib = root.join("library");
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
    (root, lib)
}

/// A drag of the row named `from` by `dy` px (the pointer's move while the button is down),
/// through the real handlers: press, move, release.
fn drag(a: &mut App, from: &str, dy: f32) {
    drag_during(a, from, dy, || {});
}

fn drag_during(a: &mut App, from: &str, dy: f32, edit: impl FnOnce()) {
    let i =
        a.ui.notes
            .rows
            .iter()
            .position(|r| r.label == from)
            .unwrap_or_else(|| panic!("no row {from}"));
    let r = a
        .hit_rect(Hit::NotesRow(i))
        .unwrap_or_else(|| panic!("row {from} is not on screen"));
    a.pointer_moved(r.cx(), r.cy());
    a.left_press();
    assert!(a.ui.notes_drag.is_pressed(), "{from} is not held");
    edit();
    a.pointer_moved(r.cx(), r.cy() + dy);
    a.left_release();
    a.ui.last_press = None;
    a.compose();
}

fn assert_drop_waits_for_library_lock(fixture: &str, note: &str, distance: f32) {
    let (_, lib) = drag_library(fixture);
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let src = lib.join("aaa.md");
    let dst = lib.join("zzz.md");
    let before = [std::fs::read(&src).unwrap(), std::fs::read(&dst).unwrap()];
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    drag(&mut a, note, distance);
    assert_eq!(status(&a), crate::notes::LIBRARY_BUSY);
    assert_eq!(std::fs::read(&src).unwrap(), before[0]);
    assert_eq!(std::fs::read(&dst).unwrap(), before[1]);
    drop(locked);
}

#[test]
fn a_same_group_drop_waits_for_the_shared_library_lock() {
    assert_drop_waits_for_library_lock("locked-single-group", "Beta note", 44.0);
}

#[test]
fn a_cross_group_drop_waits_for_the_shared_library_lock() {
    assert_drop_waits_for_library_lock("locked-cross-group", "Alpha note", 50.0);
}

#[test]
fn a_same_group_drop_also_waits_for_target_writers() {
    let (_, lib) = drag_library("locked-group-target");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let group = lib.join("aaa.md");
    let before = std::fs::read(&group).unwrap();
    let locked = mdshared_app::files::TargetLock::try_acquire(&group).unwrap();
    drag(&mut a, "Beta note", 44.0);
    assert_eq!(status(&a), crate::notes::LIBRARY_BUSY);
    assert_eq!(std::fs::read(&group).unwrap(), before);
    drop(locked);
}

#[test]
fn sorting_respects_the_shared_library_lock() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("locked-order");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    a.notes_choose_sort(Sort::Name);
    assert_eq!(a.ui.notes.sort(), Sort::Manual);
    assert_eq!(status(&a), crate::notes::LIBRARY_BUSY);
    assert!(!lib.join("library.ini").exists());
    drop(locked);
}

#[test]
fn reordering_groups_respects_the_shared_library_lock() {
    let (_, lib) = drag_library("locked-group-order");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    drag(&mut a, "Zeta", 134.0);
    assert_eq!(status(&a), crate::notes::LIBRARY_BUSY);
    assert!(!lib.join("library.ini").exists());
    drop(locked);
}

#[test]
fn adding_a_note_retries_off_the_window_thread() {
    let (_, lib, outside) = library("locked-add", 1);
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let file = lib.join("Personal.md");
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    a.ui.notes.pending = Some(crate::notes::Pending {
        file: file.clone(),
        note: outside,
        title: "Outside".into(),
        group: "Personal".into(),
    });
    a.library_write();
    assert!(a.library_writing);
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(150)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(!std::fs::read_to_string(&file).unwrap().contains("Outside"));
    drop(locked);
    a.woken(receive_wake(&rx));
    assert!(!a.library_writing);
    assert!(std::fs::read_to_string(&file).unwrap().contains("Outside"));
    assert!(status(&a).contains("is in Personal now"));
}

#[test]
fn closing_waits_for_a_confirmed_library_edit() {
    let (_, lib, outside) = library("close-locked-add", 1);
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    let file = lib.join("Personal.md");
    a.ui.notes.pending = Some(crate::notes::Pending {
        file: file.clone(),
        note: outside,
        title: "Outside".into(),
        group: "Personal".into(),
    });
    a.library_write();
    a.command(CommandId::Exit);
    assert!(a.exit);
    assert!(!a.ready_to_exit(Instant::now()));
    assert!(!std::fs::read_to_string(&file).unwrap().contains("Outside"));
    drop(locked);
    a.woken(receive_wake(&rx));
    assert!(a.ready_to_exit(Instant::now()));
    assert!(std::fs::read_to_string(&file).unwrap().contains("Outside"));
}

#[test]
fn closing_shows_a_library_refusal_or_partial_result_before_exiting() {
    use crate::notes::{LIBRARY_BUSY, WriteError, Written};
    let partial =
        "Added to Work.md. Could not remove the original from Personal.md. Check both groups.";
    for (result, expected) in [
        (Err(WriteError::Busy), LIBRARY_BUSY),
        (Ok(Written::DestinationOnly(partial.into())), partial),
    ] {
        let mut a = app(&[]);
        a.library_writing = true;
        a.command(CommandId::Exit);
        a.woken(Wake::LibraryWritten(result));
        assert_eq!(status(&a), expected);
        assert!(!a.library_writing);
        let until = a.ws.status_expires().unwrap();
        assert!(!a.ready_to_exit(until - Duration::from_millis(1)));
        assert!(a.ready_to_exit(until));
    }
}

#[test]
fn closing_drains_queued_opens_and_refuses_later_ones() {
    let (_, lib) = drag_library("close-open-log");
    let late = lib.join("m/Late.md");
    std::fs::write(&late, "# Late\n").unwrap();
    let group = lib.join("zzz.md");
    let body = std::fs::read_to_string(&group).unwrap();
    std::fs::write(&group, format!("{body}- [Late](m/Late.md)\n")).unwrap();
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let (entered, started) = std::sync::mpsc::channel();
    let (resume, paused) = std::sync::mpsc::channel();
    let _ = super::library::PAUSE_NEXT_OPEN_LOG.with(|gate| gate.replace(Some((entered, paused))));
    assert!(
        a.ui.notes.library().is_none(),
        "the Notes pane has never read the library"
    );
    a.note_opened(&lib.join("a/Alpha.md"));
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    a.note_opened(&lib.join("a/Beta.md"));
    a.note_opened(&lib.join("m/Mu.md"));
    a.command(CommandId::Exit);
    assert!(a.exit);
    assert!(!a.ready_to_exit(Instant::now()));
    a.note_opened(&late);
    assert!(
        a.open_log.is_none(),
        "an open after close started another worker"
    );
    resume.send(()).unwrap();
    for _ in 0..3 {
        let wake = receive_wake(&rx);
        assert!(matches!(wake, Wake::LibraryLogged(_)));
        a.woken(wake);
        assert!(!a.ready_to_exit(Instant::now()));
    }
    let drained = receive_wake(&rx);
    assert!(matches!(drained, Wake::LibraryLogDrained));
    a.woken(drained);
    assert!(a.ready_to_exit(Instant::now()));
    let log = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    for note in ["a/Alpha.md", "a/Beta.md", "m/Mu.md"] {
        assert!(log.contains(note), "{log}");
    }
    assert!(!log.contains("Late.md"), "{log}");
}

#[test]
fn closing_drains_opens_accepted_before_the_library_was_found() {
    let (_, lib, _) = library("close-during-library-look", 1);
    let mut a = app(&[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    a.note_opened(&lib.join("Personal/Budget.md"));
    a.command(CommandId::Exit);
    assert!(!a.ready_to_exit(Instant::now()));
    a.woken(Wake::Library(crate::notes::find_library_in(Some(lib))));
    assert!(!a.ws.library_offered());
    assert!(!a.ready_to_exit(Instant::now()));
    let logged = receive_wake(&rx);
    assert!(matches!(logged, Wake::LibraryLogged(_)));
    a.woken(logged);
    let drained = receive_wake(&rx);
    assert!(matches!(drained, Wake::LibraryLogDrained));
    a.woken(drained);
    assert!(a.ready_to_exit(Instant::now()));
}

#[test]
fn closing_displays_an_open_log_refusal_before_exiting() {
    let (_, lib, _) = library("close-open-refusal", 1);
    std::fs::write(lib.join("opened.ini"), "# Another app's file\n").unwrap();
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    a.note_opened(&lib.join("Personal/Budget.md"));
    a.command(CommandId::Exit);
    let refused = receive_wake(&rx);
    assert!(matches!(refused, Wake::LibraryLog(_)));
    a.woken(refused);
    let until = a.ws.status_expires().unwrap();
    assert!(a.timers(until).is_none_or(|next| next > until));
    assert!(
        !a.ready_to_exit(until),
        "the worker has yet to acknowledge the drain"
    );
    let drained = receive_wake(&rx);
    assert!(matches!(drained, Wake::LibraryLogDrained));
    a.woken(drained);
    assert!(status(&a).contains("The open was not logged"));
    assert!(!a.ready_to_exit(until - Duration::from_millis(1)));
    assert!(a.ready_to_exit(until));
}

#[test]
fn closing_dismisses_and_disables_add_confirmation() {
    let (_, lib, outside) = library("close-add-confirmation", 1);
    let mut a = app_with(&lib, &[outside.to_str().unwrap()]);
    a.command(CommandId::LibraryAdd);
    assert_eq!(
        a.ui.dialog.as_ref().map(|d| d.kind),
        Some(DialogKind::AddToLibrary)
    );
    let confirmation = a.ui.notes.pending.as_ref().unwrap().clone();
    a.library_writing = true;
    a.command(CommandId::Exit);
    assert!(a.ui.dialog.is_none());
    assert!(a.ui.notes.pending.is_none());
    assert!(!a.ws.library_offered());
    a.woken(Wake::LibraryWritten(Err(crate::notes::WriteError::Busy)));
    a.command(CommandId::LibraryAdd);
    assert!(a.ui.dialog.is_none());
    assert!(a.ui.notes.pending.is_none());
    // Even a stale confirmation routed after close must not consume the request.
    a.ui.notes.pending = Some(confirmation);
    a.library_write();
    assert!(a.ui.notes.pending.is_some());
    assert!(
        !std::fs::read_to_string(lib.join("Personal.md"))
            .unwrap()
            .contains("Outside")
    );
}

#[test]
fn closing_cancels_a_held_library_drag_and_disables_sort_and_drag() {
    let (_, lib) = drag_library("close-during-drag");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let beta = row_of(&a, "Beta note");
    let row = a.hit_rect(Hit::NotesRow(beta)).unwrap();
    a.pointer_moved(row.cx(), row.cy());
    a.left_press();
    assert!(a.ui.notes_drag.is_pressed());
    a.library_writing = true;
    a.command(CommandId::Exit);
    assert!(!a.ui.notes_drag.is_pressed());
    a.compose();
    assert!(a.hit_rect(Hit::NotesSort).is_none());
    assert!(!a.ui.notes.can_drag(beta));
}

#[test]
fn choosing_the_displayed_sort_while_a_change_is_pending_warns() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("pending-sort");
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    a.notes_choose_sort(Sort::Name);
    assert!(a.library_writing);
    assert_eq!(a.ui.notes.sort(), Sort::Manual);
    a.notes_choose_sort(Sort::Manual);
    assert_eq!(status(&a), crate::notes::LIBRARY_BUSY);
    drop(locked);
    a.woken(receive_wake(&rx));
    assert_eq!(a.ui.notes.sort(), Sort::Name);
}

#[test]
fn queued_opens_keep_their_attempts_and_timestamps_behind_a_slow_open() {
    let (_, lib) = drag_library("queued-opens");
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let (entered, started) = std::sync::mpsc::channel();
    let (resume, paused) = std::sync::mpsc::channel();
    let _ = super::library::PAUSE_NEXT_OPEN_LOG.with(|gate| gate.replace(Some((entered, paused))));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    a.opens_waiting
        .extend(
            [("a/Alpha.md", 123_456), ("a/Beta.md", 123_457)].map(|(note, secs)| {
                (
                    lib.join(note),
                    std::time::UNIX_EPOCH + Duration::from_secs(secs),
                )
            }),
        );
    a.library_found(crate::notes::find_library_in(Some(lib.clone())));
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    // The first open is still on its worker after a second worker would have timed out.
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(1000)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    drop(locked);
    resume.send(()).unwrap();
    for _ in 0..2 {
        assert!(matches!(receive_wake(&rx), Wake::LibraryLogged(_)));
    }
    let log = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    assert!(log.contains("123456 a/Alpha.md"), "{log}");
    assert!(log.contains("123457 a/Beta.md"), "{log}");
}

#[test]
fn an_open_waits_for_a_local_edit_before_retrying_the_library_lock() {
    let (_, lib, _) = library("open-during-local-edit", 1);
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let io = a.library_io.get_or_insert_with(Default::default).clone();
    let local = io.lock().unwrap();
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    a.note_opened(&lib.join("Personal/Budget.md"));
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(1000)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    drop(locked);
    drop(local);
    assert!(matches!(receive_wake(&rx), Wake::LibraryLogged(_)));
}

#[test]
fn a_busy_open_log_retries_with_the_original_time() {
    let (_, lib, _) = library("locked-open", 1);
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    let note = lib.join("Personal/Budget.md");
    let opened = std::time::UNIX_EPOCH + Duration::from_secs(123_456);
    a.opens_waiting.push((note, opened));
    a.library_found(crate::notes::find_library_in(Some(lib.clone())));
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(150)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(!lib.join("opened.ini").exists());
    drop(locked);
    assert!(matches!(receive_wake(&rx), Wake::LibraryLogged(_)));
    let log = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    assert!(log.contains("123456"), "{log}");
}

#[test]
fn an_open_log_still_busy_after_retry_is_reported() {
    let (_, lib, _) = library("open-stays-busy", 1);
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    let locked = mdshared_app::library::LibraryLock::try_acquire(&lib).unwrap();
    a.note_opened(&lib.join("Personal/Budget.md"));
    a.woken(receive_wake(&rx));
    assert_eq!(status(&a), crate::notes::OPEN_LOG_BUSY);
    assert!(!lib.join("opened.ini").exists());
    drop(locked);
}

#[test]
fn a_drag_will_not_copy_a_replaced_source_line_even_if_the_destination_lists_the_note() {
    let (_, lib) = drag_library("drag-replaced-source");
    let source = lib.join("aaa.md");
    let destination = lib.join("zzz.md");
    let edited = "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Other](<a/Beta.md>)\n";
    let before = "# Kappa\n\n- [Mu note](<m/Mu.md>)\n- [Already here](<a/Alpha.md>)\n";
    std::fs::write(&destination, before).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag_during(&mut a, "Alpha note", 50.0, || {
        std::fs::write(&source, edited).unwrap();
    });
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), before);
    assert_eq!(std::fs::read_to_string(&source).unwrap(), edited);
    assert!(status(&a).contains("nothing was moved"), "{}", status(&a));
}

#[test]
fn a_drag_does_not_overflow_the_destination_library_file() {
    let (_, lib) = drag_library("drag-oversize");
    let source = lib.join("aaa.md");
    let destination = lib.join("zzz.md");
    let original = std::fs::read(&source).unwrap();
    let mut before = std::fs::read(&destination).unwrap();
    // Leave just enough room that the existing UTF-8 BOM matters to the reader's limit.
    let added = b"- [Alpha note](<a/Alpha.md>)\n".len();
    before.resize(mdshared_app::library::MAX_FILE_BYTES - added + 2 - 3, b'x');
    before.splice(..0, [0xef, 0xbb, 0xbf]);
    std::fs::write(&destination, &before).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag(&mut a, "Alpha note", 50.0);
    assert_eq!(std::fs::read(&destination).unwrap().len(), before.len());
    assert!(std::fs::read(&destination).unwrap() == before);
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert!(status(&a).contains("too large"), "{}", status(&a));
}

#[test]
fn a_refused_sort_keeps_manual_rows_and_dragging() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("sort-refused");
    let ini = lib.join("library.ini");
    std::fs::write(&ini, "someone else's file\n").unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    click(&mut a, Hit::NotesSort);
    a.choose(Act::NotesSort(Sort::Name), false);
    assert_eq!(a.ui.notes.sort(), Sort::Manual);
    assert!(a.ui.notes.can_drag(row_of(&a, "Beta note")));
    assert!(row_of(&a, "Beta note") < row_of(&a, "Alpha note"));
    assert!(status(&a).contains("The sort could not be kept"));
    assert_eq!(
        std::fs::read_to_string(&ini).unwrap(),
        "someone else's file\n"
    );
}

#[test]
fn a_source_removal_that_hides_the_entry_limit_does_not_write_the_destination() {
    let (_, lib) = drag_library("drag-source-entry-limit");
    let source = lib.join("aaa.md");
    let destination = lib.join("zzz.md");
    let mut expanded = std::fs::read_to_string(&source).unwrap();
    expanded.push_str(&"- [Extra](<a/Beta.md>)\n".repeat(mdshared_app::library::MAX_ENTRIES - 1));
    let before = std::fs::read_to_string(&destination).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag_during(&mut a, "Alpha note", 50.0, || {
        std::fs::write(&source, &expanded).unwrap();
    });
    assert_eq!(std::fs::read_to_string(&destination).unwrap(), before);
    assert_eq!(std::fs::read_to_string(&source).unwrap(), expanded);
    assert!(status(&a).contains("nothing was moved"), "{}", status(&a));
}

#[test]
fn a_source_that_would_still_exceed_the_byte_limit_with_its_bom_is_not_copied() {
    let (_, lib) = drag_library("drag-source-byte-limit");
    let source = lib.join("aaa.md");
    let destination = lib.join("zzz.md");
    let before = std::fs::read(&destination).unwrap();
    let mut edited = std::fs::read(&source).unwrap();
    let line = b"- [Alpha note](<a/Alpha.md>)\n";
    edited.resize(mdshared_app::library::MAX_FILE_BYTES + line.len() - 2, b'x');
    edited.splice(..0, [0xef, 0xbb, 0xbf]);
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag_during(&mut a, "Alpha note", 50.0, || {
        std::fs::write(&source, &edited).unwrap();
    });
    assert_eq!(std::fs::read(&destination).unwrap(), before);
    assert!(std::fs::read(&source).unwrap() == edited);
    assert!(status(&a).contains("too large"), "{}", status(&a));
}

#[test]
fn a_busy_source_after_destination_publication_refreshes_both_groups_and_reports_the_copy() {
    let (_, lib) = drag_library("drag-source-busy");
    let source = lib.join("aaa.md");
    let destination = lib.join("zzz.md");
    let keep_source = mdshared_app::files::TargetLock::try_acquire(&source).unwrap();
    let original = std::fs::read(&source).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag(&mut a, "Alpha note", 50.0);
    assert_eq!(std::fs::read(&source).unwrap(), original);
    let text = std::fs::read_to_string(&destination).unwrap();
    assert_eq!(text.matches("a/Alpha.md").count(), 1);
    assert_eq!(
        a.ui.notes
            .rows
            .iter()
            .filter(|row| row.label == "Alpha note")
            .count(),
        2
    );
    let message = status(&a);
    assert!(
        message.contains("Added to zzz.md. Could not remove the original from aaa.md."),
        "{message}"
    );
    drop(keep_source);
}

/// In the Manual sort a note drags into the place between two rows of its own file: the line
/// moves (`move_note_before`, or to a section's end), and the pane is the new order.
#[test]
fn a_note_drags_to_another_place_in_its_group() {
    let (_, lib) = drag_library("drag-note");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    // Beta down one row: the pointer lands in Alpha's bottom half, the place before the row
    // after it — the end of the group's own notes, after Alpha.
    drag(&mut a, "Beta note", 44.0);
    assert_eq!(
        std::fs::read_to_string(lib.join("aaa.md")).unwrap(),
        "# Zeta\n\n- [Alpha note](<a/Alpha.md>)\n- [Beta note](<a/Beta.md>)\n"
    );
    let notes: Vec<&str> =
        a.ui.notes
            .rows
            .iter()
            .filter(|r| r.kind != Kind::Group)
            .map(|r| r.label.as_str())
            .collect();
    assert_eq!(notes, ["Alpha note", "Beta note", "Mu note"]);
}

/// A note dragged into another group: the new place is written first and the old line goes
/// second, so that whatever goes wrong the note is listed somewhere. Only the note's line
/// moves — as it was written, brackets included (F5) — and the rest of both files is what
/// it was.
#[test]
fn a_note_drags_into_another_group() {
    let (_, lib) = drag_library("drag-across");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    // Alpha down one and a half rows: into Kappa's group, in Mu's top half, above it.
    drag(&mut a, "Alpha note", 50.0);
    assert_eq!(
        std::fs::read_to_string(lib.join("aaa.md")).unwrap(),
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n"
    );
    assert_eq!(
        std::fs::read_to_string(lib.join("zzz.md")).unwrap(),
        "# Kappa\n\n- [Alpha note](<a/Alpha.md>)\n- [Mu note](<m/Mu.md>)\n",
        "the new place first, above Mu, the link as it was written"
    );
}

/// A note whose link is written in a form the rebuild changed keeps it exactly as written
/// when it drags to another group (the toolkit's F5): `%20` stays `%20`, the `<>` around a
/// target stay, and a drop at a section's (or a group's own notes') end writes it as
/// written too. With the change undone — the line rebuilt from the title and the path,
/// `add_note_before` / `add_note_in_group` — the `%20` came back as a space in `<>`.
#[test]
fn a_note_dragged_to_another_group_keeps_its_link_as_written() {
    let root = scratch("drag-written");
    let lib = root.join("library");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(
        lib.join("aaa.md"),
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [My Plan](<a/My%20Plan.md>)\n",
    )
    .unwrap();
    std::fs::write(lib.join("zzz.md"), "# Kappa\n\n- [Mu note](<m/Mu.md>)\n").unwrap();
    std::fs::create_dir_all(lib.join("a")).unwrap();
    std::fs::write(lib.join("a/Beta.md"), "# Beta\n").unwrap();
    std::fs::write(lib.join("a/My Plan.md"), "# My Plan\n").unwrap();
    std::fs::create_dir_all(lib.join("m")).unwrap();
    std::fs::write(lib.join("m/Mu.md"), "# Mu\n").unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    // My Plan down one and a half rows: into Kappa's group, above Mu.
    drag(&mut a, "My Plan", 50.0);
    assert_eq!(
        std::fs::read_to_string(lib.join("zzz.md")).unwrap(),
        "# Kappa\n\n- [My Plan](<a/My%20Plan.md>)\n- [Mu note](<m/Mu.md>)\n",
        "the link as it was written, not rebuilt"
    );
    assert_eq!(
        std::fs::read_to_string(lib.join("aaa.md")).unwrap(),
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n",
        "the old line goes, the rest of the file as it was"
    );
    // Beta after it, past Mu's bottom half: the end of the group's own notes, as written
    // again.
    drag(&mut a, "Beta note", 96.0);
    assert_eq!(
        std::fs::read_to_string(lib.join("zzz.md")).unwrap(),
        "# Kappa\n\n- [My Plan](<a/My%20Plan.md>)\n- [Mu note](<m/Mu.md>)\n- [Beta note](<a/Beta.md>)\n",
        "the note at the section's end, its link as written"
    );
    let _ = root;
}

/// A group header drags below another group: `Order::move_group` puts it there, `library.ini`
/// keeps the order, and the pane's groups follow it.
#[test]
fn a_group_drags_below_another_group() {
    let (_, lib) = drag_library("drag-group");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    // Zeta (the first group) down past Kappa's row: the end of the groups, below it.
    drag(&mut a, "Zeta", 134.0);
    assert_eq!(
        std::fs::read_to_string(lib.join("library.ini")).unwrap(),
        "[library]\nsort=manual\ngroup=zzz.md\ngroup=aaa.md\n",
        "the groups' order in the library's own file"
    );
    let groups: Vec<&str> =
        a.ui.notes
            .rows
            .iter()
            .filter(|r| r.kind == Kind::Group)
            .map(|r| r.label.as_str())
            .collect();
    assert_eq!(groups, ["Kappa", "Zeta"]);
}

/// Escape puts the held row back: nothing is written, and the rows are what they were.
#[test]
fn escape_cancels_a_drag_and_nothing_moves() {
    let (_, lib) = drag_library("drag-escape");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let before = std::fs::read_to_string(lib.join("aaa.md")).unwrap();
    let i = row_of(&a, "Beta note");
    let r = a.hit_rect(Hit::NotesRow(i)).unwrap();
    a.pointer_moved(r.cx(), r.cy());
    a.left_press();
    a.pointer_moved(r.cx(), r.cy() + 44.0);
    assert!(a.ui.notes_drag.is_dragging());
    a.key_named(KeyName::Escape, None);
    a.compose();
    assert!(!a.ui.notes_drag.is_pressed(), "the drag is cancelled");
    assert_eq!(
        std::fs::read_to_string(lib.join("aaa.md")).unwrap(),
        before,
        "nothing was written"
    );
    // The pane still answers: the same click opens the note, as ever.
    let tabs = a.ws.tab_count();
    click(&mut a, Hit::NotesRow(i));
    assert_eq!(a.ws.tab_count(), tabs + 1);
}

/// The window losing the focus (Alt+Tab mid-drag) cancels the held row: no release is faked,
/// and nothing is written.
#[test]
fn a_lost_press_cancels_the_drag_and_nothing_moves() {
    let (_, lib) = drag_library("drag-lost");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    let before = std::fs::read_to_string(lib.join("aaa.md")).unwrap();
    let i = row_of(&a, "Beta note");
    let r = a.hit_rect(Hit::NotesRow(i)).unwrap();
    a.pointer_moved(r.cx(), r.cy());
    a.left_press();
    a.pointer_moved(r.cx(), r.cy() + 44.0);
    assert!(a.ui.notes_drag.is_dragging());
    a.end_held();
    a.compose();
    assert!(!a.ui.notes_drag.is_pressed());
    assert_eq!(std::fs::read_to_string(lib.join("aaa.md")).unwrap(), before);
}

/// In every other sort nothing drags: a press and a move on a note leave it where it is, and
/// the release is the click it always was (the note opens). A section never holds.
#[test]
fn no_drag_outside_the_manual_sort() {
    let (_, lib) = drag_library("drag-other");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    a.ui.notes
        .choose_sort(mdshared_app::library::order::Sort::Name)
        .unwrap();
    a.compose();
    let before = std::fs::read_to_string(lib.join("aaa.md")).unwrap();
    let tabs = a.ws.tab_count();
    // A press and a move on a note: no drag arms, and the release away from the row is
    // nothing (a button not released where it was pressed).
    let i = row_of(&a, "Beta note");
    let r = a.hit_rect(Hit::NotesRow(i)).unwrap();
    a.pointer_moved(r.cx(), r.cy());
    a.left_press();
    a.pointer_moved(r.cx(), r.cy() + 44.0);
    a.left_release();
    a.ui.last_press = None;
    a.compose();
    assert!(!a.ui.notes_drag.is_pressed(), "no drag in another sort");
    assert_eq!(std::fs::read_to_string(lib.join("aaa.md")).unwrap(), before);
    assert_eq!(a.ws.tab_count(), tabs, "the move was no drop and no click");
    // A plain press and release on the row is the click it always was: the note opens.
    click(&mut a, Hit::NotesRow(i));
    assert_eq!(a.ws.tab_count(), tabs + 1);
    // A section row does not hold either: the click folds it.
    let rows = a.ui.notes.rows.len();
    let zeta = row_of(&a, "Zeta");
    click(&mut a, Hit::NotesRow(zeta));
    assert!(
        a.ui.notes.rows.len() < rows,
        "the section folded, as a click does"
    );
}

#[test]
fn a_note_the_library_lists_but_disk_does_not_is_listed_and_cannot_be_chosen() {
    use super::tests::type_text;
    use crate::palette::Target;
    let (_, lib, _) = library("palette-gone", 1);
    let mut a = app_with(&lib, &[]);
    a.command(CommandId::CommandPalette);
    a.compose();
    type_text(&mut a, "gone");
    assert!(
        palette_targets(&a)
            .iter()
            .any(|t| matches!(t, Target::Note(p) if p.ends_with("Gone.md"))),
        "{:?}",
        palette_targets(&a)
    );
    let tabs = a.ws.tab_count();
    a.key_named(KeyName::Enter, None);
    a.compose();
    assert_eq!(a.ws.tab_count(), tabs, "a missing note opens no tab");
    assert!(a.ui.palette.is_some(), "and the card stays open");
}

#[test]
fn the_page_menu_offers_adding_the_file_only_when_there_is_a_library() {
    let ctx = crate::workspace::PageContext {
        editable: true,
        ..Default::default()
    };
    let offered = |library: bool| {
        crate::overlays::page_menu(&ctx, library, 0.0, 0.0)
            .items
            .iter()
            .any(|i| i.id == Act::Cmd(CommandId::LibraryAdd))
    };
    assert!(offered(true));
    assert!(!offered(false));
}

#[test]
fn a_library_folder_that_is_not_there_offers_no_add_and_writes_nothing() {
    let root = scratch("nofolder-add");
    let note = root.join("Outside.md");
    std::fs::write(&note, "# Outside\n").unwrap();
    let mut a = app(&[]);
    let missing = root.join("not-made");
    a.ui.notes = Notes::new(Some(missing.clone()));
    a.ws.set_library_offered(a.ui.notes.available);
    a.ws.open(&note).unwrap();
    a.compose();
    assert!(!a.ui.notes.available);
    let items = crate::overlays::tab_menu(&a.ws, 0, a.ui.notes.available, 0.0, 0.0).items;
    assert!(
        !items
            .iter()
            .any(|i| i.id == Act::TabCmd(CommandId::LibraryAdd, 0))
    );
    a.command(CommandId::LibraryAdd);
    a.compose();
    assert_eq!(status(&a), crate::notes::NO_FOLDER);
    assert!(a.ui.dialog.is_none());
    assert!(!missing.exists(), "no folder was made behind mdedit's back");
}

/// Audit 4, E5: the palette resolves the library's notes once per read of the library, when it
/// first lists them, and asks the disk nothing about them after that: not as the reader types
/// (each change between an empty box and a typed one builds the list again), not when it is
/// opened again. It was a `canonicalize` per note at each: 20 ms a keystroke with 400 notes.
#[test]
fn the_palette_asks_the_disk_nothing_about_the_notes_as_the_reader_types() {
    use super::tests::type_text;
    use crate::workspace::RESOLVES;
    let (_, lib, _) = library("palette-typing", 2);
    let mut a = app_with(&lib, &["linked.md"]);
    let count = || RESOLVES.with(|n| n.get());
    let before = count();
    a.command(CommandId::CommandPalette);
    a.compose();
    let once = count();
    assert_eq!(once - before, 2, "the two notes, resolved once");
    for _ in 0..3 {
        type_text(&mut a, "b");
        a.key_named(KeyName::Backspace, None);
        a.compose();
    }
    a.key_named(KeyName::Escape, None);
    a.command(CommandId::CommandPalette);
    a.compose();
    type_text(&mut a, "bu");
    assert_eq!(count(), once, "nothing more was resolved");
    // A note open in a tab is still left out by the key resolved for it.
    a.key_named(KeyName::Escape, None);
    a.ws.open(&lib.join("Personal/Budget.md")).unwrap();
    a.command(CommandId::CommandPalette);
    a.compose();
    type_text(&mut a, "budget");
    let notes = palette_targets(&a);
    assert!(
        !notes
            .iter()
            .any(|t| matches!(t, crate::palette::Target::Note(_))),
        "{notes:?}"
    );
    // Read again (Refresh), the library's notes are resolved again, once.
    a.key_named(KeyName::Escape, None);
    a.notes_refresh();
    let read = count();
    a.command(CommandId::CommandPalette);
    a.compose();
    type_text(&mut a, "x");
    assert_eq!(count() - read, 2);
}

/// Audit 4, E6 and D3: a library file in another code page is refused by the shared writer and
/// left as it was, byte for byte, and the status strip says why in the viewer's words.
#[test]
fn a_library_file_that_is_not_utf8_is_left_as_it_is_and_the_reader_is_told_why() {
    let (_, lib, outside) = library("not-utf8", 1);
    // `- [Çağrı](<cagri.md>)` in Windows-1254: Ç is C7, ğ is F0, ı is FD.
    let before: &[u8] = b"# Personal\n\n- [\xC7a\xF0r\xFD](<cagri.md>)\n";
    std::fs::write(lib.join("Personal.md"), before).unwrap();
    let mut a = app_with(&lib, &[]);
    a.ws.set_library_ok();
    a.ws.open(&outside).unwrap();
    a.compose();
    a.command(CommandId::LibraryAdd);
    a.compose();
    assert_eq!(std::fs::read(lib.join("Personal.md")).unwrap(), before);
    assert_eq!(
        status(&a),
        "Personal.md is not UTF-8 text, so nothing was written. Save it as UTF-8 in mdedit first."
    );
}

/// Audit 4, E12: a window does not look for the library on the way to its first frame. Neither
/// mdedit's settings file nor the folder it names is read when the window is made; the loop's
/// start, `loop_ready` (the call `run` makes), looks on a helper thread, and its answer offers
/// the face and the add. Review of the audit 4 fixes, W2: the look is driven through that call,
/// with a test proxy; T5: the settings file is this window's own, not a process-wide
/// `MDEDIT_SETTINGS` every other test would see.
#[test]
fn a_window_looks_for_the_library_after_it_is_made_not_before() {
    let root = scratch("launch-look");
    let lib = root.join("library");
    std::fs::create_dir_all(&lib).unwrap();
    let settings = root.join("settings.ini");
    std::fs::write(
        &settings,
        format!("[preferences]\nlibrary_dir={}\n", lib.display()),
    )
    .unwrap();
    let args = Args {
        files: vec![super::tests::fixture("linked.md")],
        dark: Some(true),
        files_pane: Some(true),
        outline_pane: Some(true),
        no_session: true,
        ..Args::default()
    };
    let mut a = App::with_library_settings(args, Workspace::new(None), None, Some(settings));
    a.scale = 1.0;
    a.size = (1280, 800);
    a.setup();
    a.compose();
    assert!(
        a.ui.notes.dir.is_none() && !a.ui.notes.has_switch(),
        "nothing was looked at when the window was made"
    );
    assert!(!a.ws.library_offered());
    let (tx, rx) = std::sync::mpsc::channel();
    a.loop_ready(LoopProxy::Test(tx));
    let wake = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the window looks for the library as its loop starts");
    match &wake {
        Wake::Library(found) => {
            assert_eq!(found.dir.as_deref(), Some(lib.as_path()));
            assert!(found.available);
        }
        _ => panic!("the first wake is the library's"),
    }
    a.woken(wake);
    a.compose();
    assert!(a.ui.notes.has_switch() && a.ws.library_offered());
    assert!(
        a.hit_rect(Hit::PaneFace(1)).is_some(),
        "the head offers the face"
    );
}

/// Audit 4, E12: the face's empty state is drawn on every repaint, so it is what the folder was
/// at the last read, not a look at the disk each time; Refresh looks again.
#[test]
fn the_empty_face_says_what_the_folder_was_at_the_last_read() {
    let root = scratch("empty-state");
    let lib = root.join("library");
    std::fs::create_dir_all(&lib).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    assert_eq!(a.ui.notes.empty(), Some(crate::notes::NO_NOTES));
    std::fs::remove_dir_all(&lib).unwrap();
    a.wants_frame = true;
    a.compose();
    assert_eq!(a.ui.notes.empty(), Some(crate::notes::NO_NOTES));
    click(&mut a, Hit::NotesRefresh);
    assert_eq!(a.ui.notes.empty(), Some(crate::notes::NO_FOLDER));
}

/// Saves `text` over the library file named `name` each time a move is about to check that
/// file's stamp for a write, from the `nth` such time on: mdedit saving it in the window
/// between the pane's read and its write.
fn save_before_write(lib: &Path, name: &'static str, nth: usize, text: &'static str) {
    let file = lib.join(name);
    let mut seen = 0;
    crate::notes::test_gates::before_write::set(move |about_to_write| {
        if about_to_write.file_name() == file.file_name() {
            seen += 1;
            if seen >= nth {
                std::fs::write(&file, text).unwrap();
            }
        }
    });
}

/// Release review 1: a group file saved by another program between the read and the write of
/// a move in it is not written over. With the stamp check undone the move's text replaces
/// the save and the new line is lost.
#[test]
fn a_group_file_saved_between_a_moves_read_and_write_is_not_overwritten() {
    let (_, lib) = drag_library("stamp-same-file");
    let saved = "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n- [Saved meanwhile](<a/New.md>)\n";
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    save_before_write(&lib, "aaa.md", 1, saved);
    drag(&mut a, "Beta note", 44.0);
    assert_eq!(std::fs::read_to_string(lib.join("aaa.md")).unwrap(), saved);
    assert!(status(&a).contains("nothing was moved"), "{}", status(&a));
    assert!(
        a.ui.notes.rows.iter().all(|r| r.label != "Saved meanwhile"),
        "the pane says to refresh; it does not read by itself"
    );
}

#[test]
fn a_same_group_drop_checks_bytes_even_when_the_file_stamp_matches() {
    let (_, lib) = drag_library("same-stamp-group");
    let file = lib.join("aaa.md");
    let read = std::fs::read_to_string(&file).unwrap();
    let saved = read.replace("# Zeta", "# Work");
    assert_eq!(saved.len(), read.len());
    let stamp = mdshared_app::files::stamp(&file);
    let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
    let other = file.clone();
    crate::notes::test_gates::before_write::set(move |_| {
        std::fs::write(&other, &saved).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&other)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(mdshared_app::files::stamp(&other), stamp);
    });
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag(&mut a, "Beta note", 44.0);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        read.replace("# Zeta", "# Work")
    );
    assert!(status(&a).contains("nothing was moved"), "{}", status(&a));
}

/// The same for the file a note is dragged into: saved between its read and its write, it is
/// left as saved and the source keeps its line.
#[test]
fn a_destination_saved_between_its_read_and_write_is_not_overwritten() {
    let (_, lib) = drag_library("stamp-destination");
    let saved = "# Kappa\n\n- [Mu note](<m/Mu.md>)\n- [Saved meanwhile](<m/New.md>)\n";
    let source = std::fs::read_to_string(lib.join("aaa.md")).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    save_before_write(&lib, "zzz.md", 1, saved);
    drag(&mut a, "Alpha note", 50.0);
    assert_eq!(std::fs::read_to_string(lib.join("zzz.md")).unwrap(), saved);
    assert_eq!(std::fs::read_to_string(lib.join("aaa.md")).unwrap(), source);
    assert!(
        status(&a).contains("zzz.md changed since it was read"),
        "{}",
        status(&a)
    );
}

/// A source saved after its read and before the destination is written: nothing is written
/// at all, where the unchecked move wrote the note into the destination first.
#[test]
fn a_source_saved_before_the_destination_write_stops_the_move() {
    let (_, lib) = drag_library("stamp-source-early");
    let saved = "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n- [Saved meanwhile](<a/New.md>)\n";
    let destination = std::fs::read_to_string(lib.join("zzz.md")).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    save_before_write(&lib, "aaa.md", 1, saved);
    drag(&mut a, "Alpha note", 50.0);
    assert_eq!(
        std::fs::read_to_string(lib.join("zzz.md")).unwrap(),
        destination
    );
    assert_eq!(std::fs::read_to_string(lib.join("aaa.md")).unwrap(), saved);
    assert!(
        status(&a).contains("aaa.md changed since it was read"),
        "{}",
        status(&a)
    );
}

/// The line a drop goes above is from the last load. When another note stands on that line
/// of the destination now, the drop is refused: undone, Alpha was written above "Other".
#[test]
fn a_drop_above_a_line_that_is_now_another_note_is_refused() {
    let (_, lib) = drag_library("before-other-file");
    let edited = "# Kappa\n\n- [Other](<a/Beta.md>)\n- [Mu note](<m/Mu.md>)\n";
    let source = std::fs::read_to_string(lib.join("aaa.md")).unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag_during(&mut a, "Alpha note", 50.0, || {
        std::fs::write(lib.join("zzz.md"), edited).unwrap();
    });
    assert_eq!(std::fs::read_to_string(lib.join("zzz.md")).unwrap(), edited);
    assert_eq!(std::fs::read_to_string(lib.join("aaa.md")).unwrap(), source);
    assert!(
        status(&a).contains("zzz.md changed on disk"),
        "{}",
        status(&a)
    );
}

/// The same inside one file: the held note still stands on its line, but the note it was
/// dropped above has been replaced by another.
#[test]
fn a_drop_in_its_own_file_above_a_line_that_is_now_another_note_is_refused() {
    let (_, lib) = drag_library("before-same-file");
    let file = lib.join("aaa.md");
    std::fs::write(
        &file,
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n- [Gamma note](<a/Gamma.md>)\n",
    )
    .unwrap();
    let edited = "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Other](<a/Other.md>)\n- [Gamma note](<a/Gamma.md>)\n";
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    // Gamma up into Alpha's top half: the place above Alpha, line 4.
    drag_during(&mut a, "Gamma note", -40.0, || {
        std::fs::write(&file, edited).unwrap();
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    assert!(status(&a).contains("nothing was moved"), "{}", status(&a));
}

/// The control for the test above: with the file as loaded, the same drag moves Gamma above
/// Alpha.
#[test]
fn a_drop_above_the_note_shown_moves_the_note() {
    let (_, lib) = drag_library("before-same-file-control");
    let file = lib.join("aaa.md");
    std::fs::write(
        &file,
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Alpha note](<a/Alpha.md>)\n- [Gamma note](<a/Gamma.md>)\n",
    )
    .unwrap();
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag(&mut a, "Gamma note", -40.0);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "# Zeta\n\n- [Beta note](<a/Beta.md>)\n- [Gamma note](<a/Gamma.md>)\n- [Alpha note](<a/Alpha.md>)\n"
    );
}

/// Release review 3: an open is logged when the Notes face was never shown in this window,
/// so the library was never read here: the worker reads it for its listing. Undone, the
/// open returned at once and no wake ever came.
#[test]
fn an_open_is_logged_when_the_library_was_never_read_in_this_window() {
    let (_, lib) = drag_library("opened-unread");
    let mut a = app_with(&lib, &[]);
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx));
    assert!(a.ui.notes.library().is_none(), "the face was never shown");
    let alpha = lib.join("a/Alpha.md");
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(alpha)));
    assert!(matches!(receive_wake(&rx), Wake::LibraryLogged(_)));
    let log = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    assert!(log.contains("a/Alpha.md"), "{log}");
    // A file the library does not list is still not logged, and nothing is said.
    let outside = lib.parent().unwrap().join("Outside.md");
    std::fs::write(&outside, "# Outside\n").unwrap();
    a.woken(Wake::Note(crate::workspace::NoteEvent::Opened(outside)));
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    let after = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    assert_eq!(after, log);
}

/// A launch from Explorer: the file is open before the loop's sink is named and before the
/// library has been looked for. The open is told when the sink is named, waits for the
/// look, and is logged with the time it was opened at. Undone, either the sink never heard
/// of it or the open was dropped for want of a library.
#[test]
fn a_launch_files_open_is_logged_once_the_library_is_found() {
    let (_, lib) = drag_library("opened-launch");
    let alpha = lib.join("a/Alpha.md");
    // No library known yet, as a window is before its look comes back.
    let mut a = app(&[]);
    a.ws.open(&alpha).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    a.proxy = Some(LoopProxy::Test(tx.clone()));
    a.ws.set_note_events(move |event| {
        let _ = tx.send(Wake::Note(event));
    });
    let told = receive_wake(&rx);
    assert!(
        matches!(&told, Wake::Note(crate::workspace::NoteEvent::Opened(p))
            if opened_file_is(p, &alpha))
    );
    a.woken(told);
    assert!(
        !lib.join("opened.ini").exists(),
        "no library to log it in yet"
    );
    a.library_found(crate::notes::find_library_in(Some(lib.clone())));
    assert!(matches!(receive_wake(&rx), Wake::LibraryLogged(_)));
    let log = std::fs::read_to_string(lib.join("opened.ini")).unwrap();
    assert!(log.contains("a/Alpha.md"), "{log}");
    // An open after a look that found no library is dropped, not kept for ever.
    let mut none = app(&[]);
    none.library_found(crate::notes::find_library_in(None));
    none.woken(Wake::Note(crate::workspace::NoteEvent::Opened(alpha)));
    assert!(none.opens_waiting.is_empty());
}

/// A dragged group writes only the groups' order: a sort another program chose since the
/// library was read here stays in `library.ini`, and the pane reads it back. Undone
/// (`Order::write`), the file said `sort=manual` again.
#[test]
fn a_dragged_group_keeps_a_sort_written_since_the_read() {
    use mdshared_app::library::order::Sort;
    let (_, lib) = drag_library("drag-group-merged");
    let mut a = app_with(&lib, &[]);
    click(&mut a, Hit::PaneFace(1));
    drag_during(&mut a, "Zeta", 134.0, || {
        std::fs::write(lib.join("library.ini"), "[library]\nsort=name\n").unwrap();
    });
    assert_eq!(
        std::fs::read_to_string(lib.join("library.ini")).unwrap(),
        "[library]\nsort=name\ngroup=zzz.md\ngroup=aaa.md\n"
    );
    assert_eq!(a.ui.notes.sort(), Sort::Name);
}
