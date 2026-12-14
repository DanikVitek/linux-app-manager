#[cfg(all(target_arch = "wasm32", any(feature = "csr", feature = "hydrate")))]
fn main() {
    use linux_app_manager_ui::App;

    console_error_panic_hook::set_once();

    #[cfg(feature = "hydrate")]
    leptos::mount::hydrate_body(App);

    #[cfg(all(feature = "csr", not(feature = "hydrate")))]
    leptos::mount::mount_to_body(App);
}

#[cfg(not(all(target_arch = "wasm32", any(feature = "csr", feature = "hydrate"))))]
fn main() {}
