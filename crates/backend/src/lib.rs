//! Native Linux application management backend (XDG discovery, installation, MIME, registry).

pub mod apps;
pub mod cli;
pub mod desktop;
pub mod error;
pub mod host;
pub mod install;
pub mod paths;
pub mod registry;
pub mod settings;
pub mod state;
pub mod util;

pub use error::{
    Error,
    Result,
};
pub use host::HostActions;
pub use state::AppState;
