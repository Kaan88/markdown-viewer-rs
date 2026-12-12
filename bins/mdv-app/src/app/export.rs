//! Export as HTML and Print: the active document written as one self-contained HTML file.
//!
//! Export asks where to save in the system's Save dialog, which runs on a helper thread like the
//! Open dialogs; the HTML is then made on that same thread (formulas and diagrams are drawn by
//! the engine process, which can take a moment) and the window only hears how it went. Print has
//! no dialog: it writes the page to a private file of the user's own and opens it in the default browser, which
//! shows its own print dialog. Neither touches the page on screen.

use super::*;
use mdview_core::Document;
use mdview_render::{ExportOptions, Theme, export_html};

/// How an export or print went, sent from its helper thread to the window.
pub enum Progress {
    /// The destination is chosen (or Print started) and the page is being made.
    Working,
    /// The file was written.
    Saved(PathBuf),
    /// The browser was started on the printable page.
    Printing,
    Failed(&'static str),
    /// The Save dialog was closed without a file, or could not open.
    Cancelled,
}

const WORKING: &str = "Exporting…";
const PRINT_WORKING: &str = "Preparing to print…";
const PRINT_OPENED: &str = "Opened in the browser to print";
const FAILED_WRITE: &str = "Could not save the HTML file";
pub(super) const FAILED_PRINT: &str = "Could not open the browser to print";
const FAILED_NO_FOLDER: &str = "No private folder to print from";
const BUSY: &str = "Another export is still running";

/// Printable pages older than this are removed from the print folder at the next print.
const PRINT_KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// What the helper thread needs, copied from the active tab so the window stays free.
pub(super) struct Job {
    doc: Document,
    /// The file name without its extension: the page's title when the text has no heading.
    stem: String,
    base_dir: Option<PathBuf>,
    theme: Theme,
    remote: bool,
}

impl Job {
    /// The page, or `None` if making it failed outright: a panic must not leave the window
    /// believing an export is still running.
    fn html(&self, print: bool) -> Option<String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.page(print))).ok()
    }

    pub(super) fn page(&self, print: bool) -> String {
        let title = if self.doc.headings.is_empty() {
            self.stem.as_str()
        } else {
            ""
        };
        export_html(
            &self.doc,
            &ExportOptions {
                title,
                theme: self.theme,
                base_dir: self.base_dir.as_deref(),
                remote_images: self.remote,
                print,
            },
        )
    }
}

/// The name the Save dialog suggests: the document's, with `.html`, in the document's folder.
fn suggested(path: &Path) -> PathBuf {
    let mut out = path.to_path_buf();
    out.set_extension("html");
    out
}

/// The file the Save dialog answered with, given the `.html` extension when it has none.
fn with_extension(mut path: PathBuf) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension("html");
    }
    path
}

/// A file name made of the document's stem that no file system refuses.
fn safe_stem(stem: &str) -> String {
    let s: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    if s.trim_matches(['.', '_']).is_empty() {
        "document".to_string()
    } else {
        s
    }
}

/// The folder the printable copies are kept under (they go in `mdview-print` inside it): a place
/// of the user's own, never the shared temporary folder, where the page (the document's text and
/// pictures) could be read, or its folder made first, by another account. Beside the settings
/// file when `MDVIEW_SETTINGS` names one by an absolute path (a scratch run keeps its own), else
/// the data folder. With neither there is no safe place, and no print.
fn print_root() -> Option<PathBuf> {
    let settings = std::env::var_os("MDVIEW_SETTINGS").map(PathBuf::from);
    print_root_in(
        settings.as_deref(),
        mdshared_app::settings::data_dir("mdview"),
    )
}

/// `print_root` with the two places it looks given, so a test can name them.
fn print_root_in(settings: Option<&Path>, data_dir: Option<PathBuf>) -> Option<PathBuf> {
    settings
        .and_then(Path::parent)
        .filter(|d| d.is_absolute())
        .map(Path::to_path_buf)
        .or(data_dir)
}

/// Where a printable copy goes under `root`: one file per print.
fn print_path_in(root: &Path, stem: &str, now_ms: u128) -> PathBuf {
    root.join("mdview-print")
        .join(format!("{}-{now_ms}.html", safe_stem(stem)))
}

/// Makes `dir` (a `mdview-print` folder) for this user alone: mode 0700 on Unix. A path that is a
/// link, or not a folder, is refused, never followed; an older folder that is looser is tightened
/// (when the filesystem has modes). Whose the folder is, is checked when a page is made in it.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.file_type().is_dir() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "the print folder is not a folder",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.mode() & 0o077 != 0 {
            // Without modes (vfat, exFAT, SMB) this fails and the folder stays as it is.
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    Ok(())
}

/// The owner of a file, where there is one to compare (Unix).
#[cfg(unix)]
fn owner_of(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.uid())
}
#[cfg(not(unix))]
fn owner_of(_: &std::fs::Metadata) -> Option<u32> {
    None
}

/// Whether `name` is a page this module made: `<stem>-<digits>.html`.
fn is_print_page(name: &str) -> bool {
    name.strip_suffix(".html")
        .and_then(|n| n.rsplit_once('-'))
        .is_some_and(|(stem, ms)| {
            !stem.is_empty() && !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit())
        })
}

/// Removes printable pages of earlier days from `dir`, so the folder does not grow. Only files
/// made here (`<stem>-<digits>.html`), only plain files (a link or a folder is left alone), and
/// where `owner` is given only the ones of that owner.
fn clean_print_folder(dir: &Path, keep: Duration, owner: Option<u32>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let named = entry.file_name().to_str().is_some_and(is_print_page);
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mine = owner.is_none() || owner_of(&meta) == owner;
        let old = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > keep);
        if named && mine && old && meta.file_type().is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Writes `html` as a new printable page under `root` and returns its path. The folder is made
/// private and must be this user's; the file is made new (never through a link at its name) and
/// owner-only. On the way, pages of earlier days go, and (`legacy`) so do this user's pages that
/// older versions left in the shared temporary folder.
fn write_page(
    root: &Path,
    stem: &str,
    now_ms: u128,
    html: &str,
    legacy: Option<&Path>,
) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind, Write};
    let dir = root.join("mdview-print");
    private_dir(&dir)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for n in 0..100 {
        let path = print_path_in(root, stem, now_ms + n);
        let mut file = match options.open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // The file is ours, so its owner is this user's id: the folder must have the same one,
        // or it is somebody else's and nothing is written in it.
        let mine = file.metadata().ok().and_then(|m| owner_of(&m));
        let dir_meta = std::fs::symlink_metadata(&dir)?;
        if !dir_meta.file_type().is_dir() || mine != owner_of(&dir_meta) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "not this user's folder",
            ));
        }
        clean_print_folder(&dir, PRINT_KEEP, mine);
        let shared = legacy
            .filter(|old| std::fs::symlink_metadata(old).is_ok_and(|m| m.file_type().is_dir()));
        if let Some(old) = shared {
            clean_print_folder(old, Duration::ZERO, mine);
            let _ = std::fs::remove_dir(old);
        }
        file.write_all(html.as_bytes())?;
        return Ok(path);
    }
    Err(Error::new(ErrorKind::AlreadyExists, "no free name"))
}

fn send(proxy: &LoopProxy, progress: Progress) {
    let _ = proxy.send_event(Wake::Export(progress));
}

impl App {
    /// The active document, copied for a helper thread; `None` with no document.
    pub(super) fn export_job(&self) -> Option<Job> {
        let doc = self.ws.active_document()?.clone();
        let path = self.ws.active_tab()?.path();
        Some(Job {
            doc,
            stem: path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            base_dir: path.parent().map(Path::to_path_buf),
            theme: self.ws.export_theme(),
            remote: self.ws.remote_images_allowed(),
        })
    }

    /// Export as HTML: the Save dialog, then the file.
    pub(super) fn export_html(&mut self) {
        if self.exporting {
            self.ws.set_status(BUSY);
            return;
        }
        let (Some(job), Some(proxy)) = (self.export_job(), self.proxy.clone()) else {
            return;
        };
        let Some(path) = self.ws.active_tab().map(|t| suggested(t.path())) else {
            return;
        };
        // Set before the dialog starts: when it cannot open, its answer (a cancel) comes back as
        // an event and clears this again.
        self.exporting = true;
        platform::pick_save_async(&path, move |chosen| {
            let Some(chosen) = chosen else {
                send(&proxy, Progress::Cancelled);
                return;
            };
            let chosen = with_extension(chosen);
            send(&proxy, Progress::Working);
            let result = match job.html(false) {
                Some(html) => std::fs::write(&chosen, html.as_bytes()),
                None => Err(std::io::ErrorKind::Other.into()),
            };
            send(
                &proxy,
                match result {
                    Ok(()) => Progress::Saved(chosen),
                    Err(_) => Progress::Failed(FAILED_WRITE),
                },
            );
        });
    }

    /// Print: a printable copy in the user's own print folder, opened in the default browser.
    pub(super) fn print_page(&mut self) {
        if self.exporting {
            self.ws.set_status(BUSY);
            return;
        }
        let (Some(job), Some(proxy)) = (self.export_job(), self.proxy.clone()) else {
            return;
        };
        let root = self.print_root.clone().or_else(print_root);
        self.exporting = true;
        self.ws.set_status(PRINT_WORKING);
        let spawned = std::thread::Builder::new()
            .name("mdview-print".into())
            .spawn({
                let proxy = proxy.clone();
                move || {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis());
                    let legacy = std::env::temp_dir().join("mdview-print");
                    let made = match root {
                        None => Err(FAILED_NO_FOLDER),
                        Some(root) => job.html(true).ok_or(FAILED_PRINT).and_then(|html| {
                            write_page(&root, &job.stem, now, &html, Some(&legacy))
                                .map_err(|_| FAILED_PRINT)
                        }),
                    };
                    let path = match made {
                        Ok(path) => path,
                        Err(message) => {
                            send(&proxy, Progress::Failed(message));
                            return;
                        }
                    };
                    let opened = platform::open_file(&path, &["html", "htm"]);
                    send(
                        &proxy,
                        if opened {
                            Progress::Printing
                        } else {
                            Progress::Failed(FAILED_PRINT)
                        },
                    );
                }
            });
        if spawned.is_err() {
            self.exporting = false;
            self.ws.warn(FAILED_PRINT);
        }
    }

    /// A helper thread's report, on the window's thread.
    pub(super) fn export_progress(&mut self, progress: Progress) {
        match progress {
            Progress::Working => self.ws.set_status(WORKING),
            Progress::Saved(path) => {
                self.exporting = false;
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.ws.set_status_action(
                    &format!("Exported to {name}"),
                    NoteAction::ShowInFolder(path),
                );
            }
            Progress::Printing => {
                self.exporting = false;
                self.ws.set_status(PRINT_OPENED);
            }
            // A failure — the file not written, the browser not opened to print — has the
            // warning sign, as every refusal has.
            Progress::Failed(message) => {
                self.exporting = false;
                self.ws.warn(message);
            }
            Progress::Cancelled => self.exporting = false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_save_dialog_suggests_the_documents_name_with_html() {
        assert_eq!(
            suggested(Path::new("/docs/read me.md")),
            PathBuf::from("/docs/read me.html")
        );
        assert_eq!(
            suggested(Path::new("/docs/notes")),
            PathBuf::from("/docs/notes.html")
        );
        assert_eq!(
            with_extension(PathBuf::from("/x/out")),
            PathBuf::from("/x/out.html")
        );
        assert_eq!(
            with_extension(PathBuf::from("/x/out.htm")),
            PathBuf::from("/x/out.htm")
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mdview-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_printable_copy_gets_a_safe_name_in_its_own_folder() {
        let p = print_path_in(Path::new("/r"), "my: file/name?", 42);
        assert_eq!(p.file_name().unwrap(), "my__file_name_-42.html");
        assert_eq!(p.parent().unwrap().file_name().unwrap(), "mdview-print");
        assert_eq!(safe_stem(""), "document");
        assert_eq!(safe_stem("..."), "document");
        assert_eq!(safe_stem("Übersicht"), "Übersicht");
        assert_eq!(safe_stem(&"a".repeat(200)).len(), 60);
    }

    #[test]
    fn the_print_folder_is_beside_the_settings_file_else_the_data_folder_else_none() {
        let abs = std::env::temp_dir().join("s").join("settings.ini");
        let data = Some(PathBuf::from("/data/mdview"));
        assert_eq!(
            print_root_in(Some(&abs), data.clone()),
            Some(std::env::temp_dir().join("s"))
        );
        assert_eq!(
            print_root_in(None, data.clone()),
            Some(PathBuf::from("/data/mdview"))
        );
        // A relative settings path names no place of its own.
        assert_eq!(
            print_root_in(Some(Path::new("settings.ini")), data.clone()),
            data
        );
        // Neither: no print, and never the shared temporary folder.
        assert_eq!(print_root_in(None, None), None);
        assert_eq!(print_root_in(Some(Path::new("x/settings.ini")), None), None);
    }

    #[test]
    fn a_page_is_written_new_and_never_over_an_existing_name() {
        let root = scratch("write");
        let a = write_page(&root, "doc", 5, "one", None).unwrap();
        // The same millisecond again: the next name, the first page untouched.
        let b = write_page(&root, "doc", 5, "two", None).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "two");
        assert!(is_print_page(b.file_name().unwrap().to_str().unwrap()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_pages_made_here_leave_the_print_folder() {
        let dir = scratch("clean");
        for name in [
            "a-1.html",
            "my-doc-22.html",
            "b.html",
            "c-x.html",
            "-3.html",
            "d-4.txt",
        ] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        std::fs::create_dir(dir.join("e-5.html")).unwrap();
        // Nothing is older than a day, so nothing goes.
        clean_print_folder(&dir, PRINT_KEEP, None);
        assert!(dir.join("a-1.html").exists());
        // Everything is older than nothing, but only `<stem>-<digits>.html` files are removed.
        std::thread::sleep(Duration::from_millis(20));
        clean_print_folder(&dir, Duration::from_millis(1), None);
        assert!(!dir.join("a-1.html").exists());
        assert!(!dir.join("my-doc-22.html").exists());
        for kept in ["b.html", "c-x.html", "-3.html", "d-4.txt", "e-5.html"] {
            assert!(dir.join(kept).exists(), "{kept} was removed");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_print_folder_that_is_a_link_is_refused_and_the_target_left_alone() {
        let root = scratch("link");
        let target = root.join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("old-1.html"), "x").unwrap();
        std::os::unix::fs::symlink(&target, root.join("mdview-print")).unwrap();
        assert!(write_page(&root, "doc", 9, "secret", None).is_err());
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn the_print_folder_and_page_are_for_this_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("priv");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = root.join("mdview-print");
        // An older, looser folder is tightened.
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let page = write_page(&root, "doc", 1, "x", None).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&page), 0o600);
        let _ = std::fs::remove_dir_all(&root);
    }
}
