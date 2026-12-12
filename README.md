# Linux App Manager

A desktop application for managing applications on Linux: AppImages, archive
bundles (`.tar.gz`, `.tar.xz`, `.tar.zst`, `.zip`) and the packages already
installed by the system package manager.

The backend is a [Tauri](https://tauri.app) application written in Rust. The
frontend is [Leptos](https://leptos.dev) compiled to WebAssembly and bundled by
[Trunk](https://trunkrs.dev).

## Features

- Lists applications discovered from `.desktop` files across the XDG data
  directories, grouped by category.
- Installs AppImages and archive bundles into the user's home directory using
  conventional Linux paths.
- Rewrites bundled `.desktop` files so `Exec`, `TryExec`, `Icon` and desktop
  actions point at the installed copy.
- Installs icons into the hicolor icon theme and registers the application with
  the desktop database.
- Preserves MIME types and URI schemes, and registers default handlers directly
  in `mimeapps.list` per the Freedesktop MIME Applications Associations spec.
- Downloads bundles from a URL after verifying a user-supplied SHA-256 checksum.
- Shows installed system packages read-only (no install or removal).
- Translatable UI with English (`en-US`) and Ukrainian (`uk-UA`) catalogs.

## Installation layout

Managed applications use the standard per-user locations:

```text
~/.local/opt/<app-id>/                      application payload + manifest
~/.local/bin/<app-id>                       executable symlink
~/.local/share/applications/<app-id>.desktop
~/.local/share/icons/hicolor/<size>/apps/<app-id>.{png,svg}
~/.cache/linux-app-manager/                 downloads and extraction staging
~/.config/linux-app-manager/config.toml     settings
```

`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and `XDG_DATA_DIRS` are
honoured when set.

## Development

Requirements:

- Rust (edition 2024)
- [Trunk](https://trunkrs.dev) and the `wasm32-unknown-unknown` target
- Tauri's Linux dependencies (webkit2gtk, GTK, etc.)
- `wasm-opt` from [binaryen](https://github.com/WebAssembly/binaryen) for release
  frontend builds (`index.html` requests `data-wasm-opt="z"`)

Run the application:

```bash
cargo tauri dev
```

Build release bundles (`.deb`, `.rpm`, and `.AppImage`):

```bash
cargo tauri build
```

You can also target a specific Linux package format with `-b deb`, `-b rpm`, or `-b appimage`. Bundles are written under `target/release/bundle/`.

Run the backend tests:

```bash
cargo test -p linux-app-manager
```

Format the workspace (the rustfmt configuration uses unstable options, so
nightly is required):

```bash
cargo +nightly fmt --all
```

## Workspace

- `src/` - Leptos frontend (`linux-app-manager-ui`)
- `src-tauri/` - Tauri backend (`linux-app-manager`)
- `crates/api-types/` - request/response types shared across the IPC boundary
