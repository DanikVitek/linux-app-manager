//! Icon theme lookup and encoding for the webview.

use std::path::{
    Path,
    PathBuf,
};
use std::{
    env,
    fs,
};

use base64::Engine as _;

use crate::paths;

/// Icon sizes searched, largest first.
const SIZES: [&str; 10] = [
    "512x512", "256x256", "128x128", "96x96", "64x64", "48x48", "32x32", "24x24", "22x22", "16x16",
];

/// Extensions understood by the webview, in preference order.
const EXTENSIONS: [&str; 3] = ["png", "svg", "jpg"];

/// Find an icon file for a desktop entry `Icon` value.
pub fn resolve_icon(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let direct = Path::new(name);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }

    let data_dirs = paths::data_dirs();
    for data_dir in &data_dirs {
        let icons_dir = data_dir.join("icons");
        if !icons_dir.is_dir() {
            continue;
        }
        // Prefer hicolor, then any other installed theme.
        let mut themes: Vec<PathBuf> = Vec::new();
        let hicolor = icons_dir.join("hicolor");
        if hicolor.is_dir() {
            themes.push(hicolor);
        }
        if let Ok(entries) = fs::read_dir(&icons_dir) {
            for entry in entries.flatten() {
                if entry.file_name() == "hicolor" {
                    continue;
                }
                let path = entry.path();
                if path.is_dir() {
                    themes.push(path);
                }
            }
        }
        for theme in themes {
            if let Some(found) = search_theme(&theme, name) {
                return Some(found);
            }
        }
        for extension in EXTENSIONS {
            let candidate = data_dir.join("pixmaps").join(format!("{name}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Some(home) = env::var_os("HOME") {
        let icons_dir = PathBuf::from(home).join(".icons");
        if let Ok(entries) = fs::read_dir(&icons_dir) {
            for entry in entries.flatten() {
                if let Some(found) = search_theme(&entry.path(), name) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn search_theme(theme: &Path, name: &str) -> Option<PathBuf> {
    for size in SIZES {
        for extension in EXTENSIONS {
            let candidate = theme
                .join(size)
                .join("apps")
                .join(format!("{name}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for extension in EXTENSIONS {
        let candidate = theme
            .join("scalable")
            .join("apps")
            .join(format!("{name}.{extension}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Encode an image file as a `data:` URL, or `None` if unsupported or too large.
pub fn data_url(path: &Path) -> Option<String> {
    let mime = match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
    {
        Some(ext) if ext == "png" => "image/png",
        Some(ext) if ext == "svg" => "image/svg+xml",
        Some(ext) if ext == "jpg" || ext == "jpeg" => "image/jpeg",
        _ => return None,
    };
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > 4 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}
