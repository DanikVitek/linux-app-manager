#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
fn main() {
    use linux_app_manager_ui::App;

    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(App);
}

#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
fn main() {}
