//! Host-provided GUI operations (native file pickers and window management).

use api_types::PickedIcon;

use crate::error::Error;

/// Desktop host actions provided by the Tauri shell to server functions.
pub trait HostActions: Send + Sync {
    /// Open a native file picker for an application bundle.
    fn pick_bundle_file(&self) -> Result<Option<String>, Error>;

    /// Open a native file picker for an application icon image.
    fn pick_icon_file(&self) -> Result<Option<PickedIcon>, Error>;

    /// Close the active window (used by the standalone installer view).
    fn close_current_window(&self) -> Result<(), Error>;

    /// Transition from standalone installer mode into the full library window.
    fn open_main_window(&self) -> Result<(), Error>;
}
