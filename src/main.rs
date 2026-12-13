#[cfg(any(feature = "csr", feature = "hydrate"))]
fn main() {
    use leptos::prelude::*;
    use linux_app_manager_ui::App;

    console_error_panic_hook::set_once();

    #[cfg(feature = "hydrate")]
    leptos::mount::hydrate_body(App);

    #[cfg(all(feature = "csr", not(feature = "hydrate")))]
    mount_to_body(App);
}

#[cfg(not(any(feature = "csr", feature = "hydrate")))]
fn main() {}
