//! The guarded updater's answers (`updater::Guarded`, toolkit CS19): its typed refusals come
//! back through `Wake::Installed` and are said in mdview's words; the offer stays.

use super::tests::app;
use super::*;
use crate::updater::{InstallError, Stage};

/// An update offered and its installation begun, as the Update button begins it.
fn installing() -> App {
    let mut a = app(&["showcase.md"]);
    a.ws.preview_update("available");
    assert!(a.ws.update_begin().is_some());
    assert!(matches!(a.ws.update_stage(), Stage::Installing(_)));
    a
}

fn said(a: &App) -> String {
    a.ws.status_line()
        .map(|s| s.text.clone())
        .unwrap_or_default()
}

#[test]
fn another_copy_installing_is_said_and_the_update_is_offered_again() {
    let mut a = installing();
    a.woken(Wake::Installed(Err(InstallError::Busy)));
    assert_eq!(
        said(&a),
        "Another mdview is installing an update. Try again in a moment."
    );
    assert!(matches!(a.ws.update_bar(), Some(Stage::Available(_))));
}

#[test]
fn an_installation_changed_since_launch_asks_to_reopen() {
    let mut a = installing();
    a.woken(Wake::Installed(Err(InstallError::InstallationChanged)));
    assert_eq!(
        said(&a),
        "mdview was updated or reinstalled since this window opened. Close and reopen mdview \
         to update."
    );
    assert!(matches!(a.ws.update_bar(), Some(Stage::Available(_))));
}

#[test]
fn an_installer_needed_and_other_failures_are_said_too() {
    let mut a = installing();
    a.woken(Wake::Installed(Err(InstallError::InstallerRequired)));
    assert_eq!(
        said(&a),
        "This copy of mdview cannot update itself. Run the mdview installer to update it."
    );
    assert!(a.ws.update_begin().is_some());
    a.woken(Wake::Installed(Err(InstallError::Failed(
        "mdview.exe does not match its SHA-256".into(),
    ))));
    assert_eq!(
        said(&a),
        "The update could not be installed. Nothing was changed."
    );
    assert!(a.ws.update_begin().is_some());
    a.woken(Wake::Installed(Ok(())));
    assert!(matches!(a.ws.update_bar(), Some(Stage::Installed(_))));
}
