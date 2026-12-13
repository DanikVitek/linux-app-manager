//! Linux App Manager Leptos application (shared by SSR host and WebAssembly client).

pub mod app;
pub mod components;
pub mod format;
pub mod i18n;
pub mod server_fns;
pub mod server_transport;
#[cfg(feature = "ssr")]
pub mod ssr;

pub use app::App;
