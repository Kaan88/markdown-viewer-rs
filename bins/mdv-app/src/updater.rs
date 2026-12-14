//! Updating mdview in place: `mdshared_app::updater` with this application's name, manifest and
//! files, and `mdshared_fetch` as the transport. `docs/UPDATE.md` describes the whole flow.

use mdshared_app::updater as shared;
use mdview::update::Version;
use std::time::Duration;

pub use shared::{
    Event, Fetch, Files, Guarded, InstallError, NOT_INSTALLED, Offer, Stage, Updates,
    at_launch_label, check_due,
};

pub use mdview::update_app::APP;

/// The transport the application uses.
pub fn fetch(url: &str, max_bytes: usize, timeout: Duration) -> Result<Vec<u8>, String> {
    mdshared_fetch::fetch_file(crate::workspace::USER_AGENT, url, max_bytes, timeout)
}

pub fn current_version() -> Version {
    APP.current_version()
}

pub fn manifest_url() -> String {
    APP.manifest_url()
}

/// This process's executable and the engine beside it, when this copy can update itself.
pub fn installed_files() -> Option<Files> {
    shared::installed_files(&APP)
}

/// The updater's session for this process: what the installation was when it started
/// (`updater::Guarded`: on Windows the main executable's identity, under the install's lock for
/// every write; on macOS the bundle's). `None` for a copy that cannot update itself.
pub fn session() -> Option<Result<Guarded, InstallError>> {
    installed_files().map(|files| Guarded::new(APP, files))
}

/// mdview's words for an update the guarded session refused, or `None` for any other failure,
/// which keeps the bar's own "could not be installed" message.
pub fn refusal(e: &InstallError) -> Option<&'static str> {
    match e {
        InstallError::Busy => {
            Some("Another mdview is installing an update. Try again in a moment.")
        }
        InstallError::InstallerRequired => {
            Some("This copy of mdview cannot update itself. Run the mdview installer to update it.")
        }
        InstallError::InstallationChanged => Some(
            "mdview was updated or reinstalled since this window opened. Close and reopen \
             mdview to update.",
        ),
        _ => None,
    }
}

/// Fetches the manifest and reads it.
pub fn check(fetch: Fetch) -> Result<Option<Offer>, String> {
    shared::check(&APP, fetch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cargo_build_does_not_update_itself() {
        // The test binary runs from `target/release/deps`.
        assert_eq!(installed_files(), None);
    }

    /// Set in the copy of the test binary that `an_installed_copy_gets_a_session` runs.
    #[cfg(any(windows, target_os = "macos"))]
    const INSTALLED_COPY: &str = "MDVIEW_TEST_INSTALLED_COPY";

    /// Run a copy in the platform's install layout: a plain folder on Windows and an app bundle
    /// on macOS. Both live in a scratch folder. Linux requires a running AppImage.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn an_installed_copy_gets_a_session() {
        if let Some(expected) = std::env::var_os(INSTALLED_COPY) {
            let files = installed_files().expect("a copy in the install layout can update");
            assert_eq!(
                files.app.canonicalize().unwrap(),
                std::path::PathBuf::from(expected)
            );
            match session() {
                Some(Ok(_)) => {}
                other => panic!(
                    "no session for an installed copy: {:?}",
                    other.map(|r| r.err())
                ),
            }
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("mdview-installed-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe_name = format!("mdview{}", std::env::consts::EXE_SUFFIX);
        let (installed, exe_dir) = if cfg!(target_os = "macos") {
            let bundle = dir.join("mdview.app");
            let bin = bundle.join("Contents/MacOS");
            std::fs::create_dir_all(&bin).unwrap();
            (bundle, bin)
        } else {
            (dir.join(&exe_name), dir.clone())
        };
        let exe = exe_dir.join(exe_name);
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        if let Some(engine) = APP.engine {
            let name = format!("{engine}{}", std::env::consts::EXE_SUFFIX);
            std::fs::write(exe_dir.join(name), b"engine").unwrap();
        }
        for extra in APP.extras {
            let name = format!("{extra}{}", std::env::consts::EXE_SUFFIX);
            std::fs::write(exe_dir.join(name), b"extra").unwrap();
        }
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "updater::tests::an_installed_copy_gets_a_session",
                "--nocapture",
            ])
            .env(INSTALLED_COPY, installed.canonicalize().unwrap())
            .output();
        let _ = std::fs::remove_dir_all(&dir);
        let out = out.unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The fetcher's limits are its own now; the renderer's image cache still follows core's.
    #[test]
    fn the_fetcher_and_the_renderer_agree_on_image_limits() {
        use mdview_core::limits;
        assert_eq!(mdshared_fetch::MAX_IMAGE_BYTES, limits::MAX_IMAGE_BYTES);
        assert_eq!(mdshared_fetch::IMAGE_CACHE_BYTES, limits::IMAGE_CACHE_BYTES);
        assert_eq!(mdshared_fetch::IMAGE_TIMEOUT_MS, limits::IMAGE_TIMEOUT_MS);
    }
}
