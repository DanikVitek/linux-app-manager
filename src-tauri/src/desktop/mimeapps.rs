//! Native Freedesktop MIME Applications Associations (`mimeapps.list`) reader and writer.
//!
//! Implements the Freedesktop MIME Applications Associations Specification 1.0.1
//! directly without shelling out to `xdg-mime`:
//! - Lossless line-preserving edits (preserves comments, blank lines, unknown sections,
//!   unrelated MIME types, and key/section order).
//! - Updates `[Default Applications]`, `[Added Associations]`, and `[Removed Associations]`.
//! - Honours `XDG_CONFIG_HOME`, `XDG_CONFIG_DIRS`, `XDG_DATA_HOME`, `XDG_DATA_DIRS`, and
//!   `XDG_CURRENT_DESKTOP`.
//! - Preserves live symlinks, rejects dangling symlinks and read-only targets, preserves
//!   Unix file permissions, and writes atomically via `NamedTempFile::new_in` + `sync_all`
//!   + `persist`.

use std::io::Write as _;
use std::path::{
    Path,
    PathBuf,
};

use api_types::{
    IndexSet,
    MAX_DESKTOP_ID_LEN,
    MAX_MIME_TYPE_LEN,
};

use crate::error::Error;
use crate::paths;

const DEFAULT_APPLICATIONS: &str = "Default Applications";
const ADDED_ASSOCIATIONS: &str = "Added Associations";
const REMOVED_ASSOCIATIONS: &str = "Removed Associations";

/// A lossless, line-preserving representation of a `mimeapps.list` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MimeAppsFile {
    lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// Blank line, `#` comment, or preserved raw line outside/inside sections.
    Raw(String),
    /// Section header, e.g. `[Default Applications]`.
    Section { raw: String, name: String },
    /// Key/value entry inside a section, e.g. `text/plain=org.kde.kate.desktop;`.
    Entry {
        raw: String,
        key: String,
        value: String,
    },
}

impl MimeAppsFile {
    /// Parse a `mimeapps.list` document while preserving every line losslessly.
    pub fn parse(input: &str) -> Self {
        let mut lines = Vec::new();
        let mut in_section = false;

        for raw_line in input.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                lines.push(Line::Raw(raw_line.to_owned()));
                continue;
            }
            if let Some(section_name) = parse_section_header(trimmed) {
                in_section = true;
                lines.push(Line::Section {
                    raw: raw_line.to_owned(),
                    name: section_name.to_owned(),
                });
                continue;
            }
            if in_section
                && let Some((raw_key, raw_val)) = raw_line.split_once('=')
                && let key = raw_key.trim()
                && !key.is_empty()
            {
                lines.push(Line::Entry {
                    raw: raw_line.to_owned(),
                    key: key.to_owned(),
                    value: raw_val.trim().to_owned(),
                });
                continue;
            }
            lines.push(Line::Raw(raw_line.to_owned()));
        }

        Self { lines }
    }

    /// Render the file back to text, terminating non-empty files with `\n`.
    pub fn render(&self) -> String {
        let capacity: usize = self.lines.iter().map(|line| line.as_raw().len() + 1).sum();
        let mut out = String::with_capacity(capacity);
        for line in &self.lines {
            out.push_str(line.as_raw());
            out.push('\n');
        }
        out
    }

    /// Ordered desktop-file IDs in `[Default Applications]` for `mime`.
    pub fn default_applications(&self, mime: &str) -> Vec<Box<str>> {
        self.collect_section_list(DEFAULT_APPLICATIONS, mime)
    }

    /// Ordered desktop-file IDs in `[Added Associations]` for `mime`.
    #[cfg(test)]
    pub fn added_associations(&self, mime: &str) -> Vec<Box<str>> {
        self.collect_section_list(ADDED_ASSOCIATIONS, mime)
    }

    /// Ordered desktop-file IDs in `[Removed Associations]` for `mime`.
    pub fn removed_associations(&self, mime: &str) -> Vec<Box<str>> {
        self.collect_section_list(REMOVED_ASSOCIATIONS, mime)
    }

    /// Whether this file sets a default for `mime` or explicitly removes `desktop_file` for `mime`.
    pub fn has_override_or_removal(&self, mime: &str, desktop_file: &str) -> bool {
        !self.default_applications(mime).is_empty()
            || self
                .removed_associations(mime)
                .iter()
                .any(|entry| entry.as_ref() == desktop_file)
    }

    /// Register `desktop_id` (with or without `.desktop` suffix) as the default handler for `mime`.
    ///
    /// - Prepends `<desktop_id>.desktop` to `[Default Applications]` (deduplicated, preserving
    ///   previous defaults as fallbacks).
    /// - Prepends `<desktop_id>.desktop` to `[Added Associations]` (deduplicated, preserving
    ///   existing associations).
    /// - Removes `<desktop_id>.desktop` from `[Removed Associations]` (pruning the key if empty).
    pub fn set_default(&mut self, mime: &str, desktop_id: &str) -> Result<(), Error> {
        let mime = validate_mime_type(mime)?;
        let desktop_file = normalize_desktop_file_id(desktop_id)?;

        self.prepend_in_section(DEFAULT_APPLICATIONS, mime, &desktop_file);
        self.prepend_in_section(ADDED_ASSOCIATIONS, mime, &desktop_file);
        self.remove_from_section(REMOVED_ASSOCIATIONS, mime, &desktop_file);

        Ok(())
    }

    fn collect_section_list(&self, section: &str, mime: &str) -> Vec<Box<str>> {
        let mut seen: IndexSet<Box<str>> = IndexSet::new();
        let mut current: Option<&str> = None;

        for line in &self.lines {
            match line {
                Line::Section { name, .. } => current = Some(name.as_str()),
                Line::Entry { key, value, .. } if current == Some(section) && key == mime => {
                    for item in parse_semicolon_list(value) {
                        seen.insert(Box::from(item));
                    }
                }
                _ => {}
            }
        }

        seen.into_iter().collect()
    }

    fn prepend_in_section(&mut self, section: &str, mime: &str, desktop_file: &str) {
        let mut combined: IndexSet<Box<str>> = IndexSet::new();
        combined.insert(Box::from(desktop_file));

        let mut matching_indices: Vec<usize> = Vec::new();
        let mut first_section_idx: Option<usize> = None;
        let mut current: Option<String> = None;

        for (idx, line) in self.lines.iter().enumerate() {
            match line {
                Line::Section { name, .. } => {
                    if name == section && first_section_idx.is_none() {
                        first_section_idx = Some(idx);
                    }
                    current = Some(name.clone());
                }
                Line::Entry { key, value, .. }
                    if current.as_deref() == Some(section) && key == mime =>
                {
                    matching_indices.push(idx);
                    for item in parse_semicolon_list(value) {
                        combined.insert(Box::from(item));
                    }
                }
                _ => {}
            }
        }

        let formatted_value = format_semicolon_list(&combined);
        let new_entry = Line::Entry {
            raw: format!("{mime}={formatted_value}"),
            key: mime.to_owned(),
            value: formatted_value,
        };

        if let Some(&first_idx) = matching_indices.first() {
            self.lines[first_idx] = new_entry;
            for &dup_idx in matching_indices[1..].iter().rev() {
                self.lines.remove(dup_idx);
            }
        } else if let Some(section_idx) = first_section_idx {
            let insert_at = self.section_insert_index(section_idx);
            self.lines.insert(insert_at, new_entry);
        } else {
            if self
                .lines
                .last()
                .is_some_and(|line| !line.as_raw().trim().is_empty())
            {
                self.lines.push(Line::Raw(String::new()));
            }
            self.lines.push(Line::Section {
                raw: format!("[{section}]"),
                name: section.to_owned(),
            });
            self.lines.push(new_entry);
        }
    }

    fn remove_from_section(&mut self, section: &str, mime: &str, desktop_file: &str) {
        let mut remaining: IndexSet<Box<str>> = IndexSet::new();
        let mut matching_indices: Vec<usize> = Vec::new();
        let mut current: Option<String> = None;

        for (idx, line) in self.lines.iter().enumerate() {
            match line {
                Line::Section { name, .. } => current = Some(name.clone()),
                Line::Entry { key, value, .. }
                    if current.as_deref() == Some(section) && key == mime =>
                {
                    matching_indices.push(idx);
                    for item in parse_semicolon_list(value) {
                        if item != desktop_file {
                            remaining.insert(Box::from(item));
                        }
                    }
                }
                _ => {}
            }
        }

        if matching_indices.is_empty() {
            return;
        }

        if remaining.is_empty() {
            for &idx in matching_indices.iter().rev() {
                self.lines.remove(idx);
            }
        } else {
            let formatted_value = format_semicolon_list(&remaining);
            self.lines[matching_indices[0]] = Line::Entry {
                raw: format!("{mime}={formatted_value}"),
                key: mime.to_owned(),
                value: formatted_value,
            };
            for &dup_idx in matching_indices[1..].iter().rev() {
                self.lines.remove(dup_idx);
            }
        }
    }

    /// Find the insertion index immediately after the last non-blank line inside the section
    /// starting at `section_idx`, keeping blank separator lines before the next section intact.
    fn section_insert_index(&self, section_idx: usize) -> usize {
        let section_end = self.lines[section_idx + 1..]
            .iter()
            .position(|line| matches!(line, Line::Section { .. }))
            .map_or(self.lines.len(), |offset| section_idx + 1 + offset);

        let mut insert_at = section_end;
        while insert_at > section_idx + 1 && self.lines[insert_at - 1].as_raw().trim().is_empty() {
            insert_at -= 1;
        }
        insert_at
    }
}

impl Line {
    fn as_raw(&self) -> &str {
        match self {
            Self::Raw(raw) | Self::Section { raw, .. } | Self::Entry { raw, .. } => raw.as_str(),
        }
    }
}

/// Loaded `mimeapps.list` stack in Freedesktop precedence order.
#[derive(Debug, Clone, Default)]
pub struct MimeDefaults {
    files: Vec<MimeAppsFile>,
}

impl MimeDefaults {
    /// Load all readable `mimeapps.list` files according to XDG environment variables.
    pub fn load() -> Self {
        let desktops = current_desktops_from_env();
        let config_dirs = paths::config_dirs();
        let data_dirs = paths::data_dirs();
        Self::load_from_dirs(&config_dirs, &data_dirs, &desktops)
    }

    /// Load `mimeapps.list` files from explicit XDG directories and desktop prefixes.
    pub fn load_from_dirs(
        config_dirs: &[PathBuf],
        data_dirs: &[PathBuf],
        desktops: &[Box<str>],
    ) -> Self {
        let paths = lookup_paths(config_dirs, data_dirs, desktops);
        let mut files = Vec::new();
        for path in paths {
            if let Ok(contents) = std::fs::read_to_string(&path) {
                files.push(MimeAppsFile::parse(&contents));
            }
        }
        Self { files }
    }

    /// Resolve the effective default desktop entry id (without `.desktop`) for `mime`,
    /// skipping entries for which `is_installed` returns `false`.
    pub fn default_for(&self, mime: &str, is_installed: impl Fn(&str) -> bool) -> Option<Box<str>> {
        for file in &self.files {
            for candidate in file.default_applications(mime) {
                let stem = strip_desktop_suffix(&candidate);
                if is_installed(stem) {
                    return Some(Box::from(stem));
                }
            }
        }
        None
    }

    /// Return the subset of `mime_types` for which `app_id` is currently the active default.
    pub fn default_mimes_for(
        &self,
        app_id: &str,
        mime_types: &IndexSet<Box<str>>,
        is_installed: impl Fn(&str) -> bool,
    ) -> IndexSet<Box<str>> {
        let mut defaults = IndexSet::new();
        for mime in mime_types {
            if self.default_for(mime, &is_installed).as_deref() == Some(app_id) {
                defaults.insert(mime.clone());
            }
        }
        defaults
    }
}

/// Register `desktop_id` as the default handler for `mime` in the user's XDG `mimeapps.list`
/// (and any already-existing `$XDG_CONFIG_HOME/<desktop>-mimeapps.list` that overrides `mime`).
pub fn set_default(desktop_id: &str, mime: &str) -> Result<(), Error> {
    let desktops = current_desktops_from_env();
    set_default_in(&paths::config_home(), &desktops, desktop_id, mime)
}

/// Register `desktop_id` as the default handler for `mime` under an explicit `config_home`.
pub(crate) fn set_default_in(
    config_home: &Path,
    desktops: &[Box<str>],
    desktop_id: &str,
    mime: &str,
) -> Result<(), Error> {
    let mime = validate_mime_type(mime)?;
    let desktop_file = normalize_desktop_file_id(desktop_id)?;

    // Always update the generic user mimeapps.list.
    let main_path = config_home.join("mimeapps.list");
    update_file_set_default(&main_path, mime, &desktop_file)?;

    // If a desktop-specific override file already exists and defines/removes this MIME type,
    // update it too so it does not shadow the new default. Never create new desktop files.
    for desktop in desktops {
        let desktop_path = config_home.join(format!("{desktop}-mimeapps.list"));
        if std::fs::symlink_metadata(&desktop_path).is_err() {
            continue;
        }
        let existing = std::fs::read_to_string(&desktop_path)?;
        let parsed = MimeAppsFile::parse(&existing);
        if parsed.has_override_or_removal(mime, &desktop_file) {
            update_file_set_default(&desktop_path, mime, &desktop_file)?;
        }
    }

    Ok(())
}

fn update_file_set_default(path: &Path, mime: &str, desktop_file: &str) -> Result<(), Error> {
    let target = resolve_writable_target(path)?;
    let existing = match std::fs::read_to_string(&target) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.into()),
    };

    let mut parsed = MimeAppsFile::parse(&existing);
    parsed.set_default(mime, desktop_file)?;
    write_atomic(&target, &parsed.render())
}

/// Resolve `path` through live symlinks (so atomic writes never replace a symlink),
/// rejecting dangling symlinks, directories, and read-only targets.
fn resolve_writable_target(path: &Path) -> Result<PathBuf, Error> {
    let target = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if !path.exists() {
                return Err(Error::msg(format!(
                    "refusing to overwrite dangling symlink: {}",
                    path.display()
                )));
            }
            std::fs::canonicalize(path)?
        }
        Ok(meta) if meta.is_dir() => {
            return Err(Error::msg(format!(
                "mimeapps path is a directory: {}",
                path.display()
            )));
        }
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(err.into()),
    };

    if let Ok(meta) = std::fs::metadata(&target) {
        if meta.is_dir() {
            return Err(Error::msg(format!(
                "mimeapps target is a directory: {}",
                target.display()
            )));
        }
        if meta.permissions().readonly() {
            return Err(Error::msg(format!(
                "mimeapps file is read-only: {}",
                target.display()
            )));
        }
    }

    Ok(target)
}

fn write_atomic(target: &Path, contents: &str) -> Result<(), Error> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            Error::msg(format!(
                "invalid mimeapps target path: {}",
                target.display()
            ))
        })?;
    std::fs::create_dir_all(parent)?;

    let existing_perms = std::fs::metadata(target)
        .ok()
        .map(|meta| meta.permissions());

    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(contents.as_bytes())?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;

    if let Some(perms) = existing_perms {
        tmp.as_file().set_permissions(perms)?;
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            tmp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o644))?;
        }
    }

    tmp.persist(target).map_err(|err| Error::Io(err.error))?;
    Ok(())
}

/// Ordered candidate paths per Freedesktop MIME Applications Associations Spec 1.0.1.
pub(crate) fn lookup_paths(
    config_dirs: &[PathBuf],
    data_dirs: &[PathBuf],
    desktops: &[Box<str>],
) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity((config_dirs.len() + data_dirs.len()) * (desktops.len() + 1));
    for dir in config_dirs {
        for desktop in desktops {
            out.push(dir.join(format!("{desktop}-mimeapps.list")));
        }
        out.push(dir.join("mimeapps.list"));
    }
    for dir in data_dirs {
        let apps = dir.join("applications");
        for desktop in desktops {
            out.push(apps.join(format!("{desktop}-mimeapps.list")));
        }
        out.push(apps.join("mimeapps.list"));
    }
    out
}

/// Parse `$XDG_CURRENT_DESKTOP` into deduplicated lowercase desktop prefixes.
pub(crate) fn parse_current_desktops(raw: &str) -> Vec<Box<str>> {
    let mut seen: IndexSet<Box<str>> = IndexSet::new();
    for part in raw.split(':') {
        let trimmed = part.trim();
        if trimmed.is_empty()
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            continue;
        }
        seen.insert(trimmed.to_ascii_lowercase().into_boxed_str());
    }
    seen.into_iter().collect()
}

fn current_desktops_from_env() -> Vec<Box<str>> {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|raw| parse_current_desktops(&raw))
        .unwrap_or_default()
}

fn parse_section_header(trimmed: &str) -> Option<&str> {
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    if inner.is_empty() || inner.contains('[') || inner.contains(']') {
        return None;
    }
    Some(inner)
}

fn parse_semicolon_list(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

fn format_semicolon_list(items: &IndexSet<Box<str>>) -> String {
    let capacity: usize = items.iter().map(|item| item.len() + 1).sum();
    let mut out = String::with_capacity(capacity);
    for item in items {
        out.push_str(item);
        out.push(';');
    }
    out
}

fn strip_desktop_suffix(desktop_file: &str) -> &str {
    if desktop_file.len() >= 8
        && desktop_file.as_bytes()[desktop_file.len() - 8..].eq_ignore_ascii_case(b".desktop")
    {
        &desktop_file[..desktop_file.len() - 8]
    } else {
        desktop_file
    }
}

fn validate_mime_type(raw: &str) -> Result<&str, Error> {
    let mime = raw.trim();
    if mime.is_empty() || mime.len() > MAX_MIME_TYPE_LEN {
        return Err(Error::msg("invalid MIME type"));
    }
    let Some((major, minor)) = mime.split_once('/') else {
        return Err(Error::msg(format!("invalid MIME type: {mime}")));
    };
    if major.is_empty() || minor.is_empty() || minor.contains('/') {
        return Err(Error::msg(format!("invalid MIME type: {mime}")));
    }
    let valid_part = |part: &str| {
        !part.starts_with(['#', '-', '.'])
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'+' | b'_'))
    };
    if !valid_part(major) || !valid_part(minor) {
        return Err(Error::msg(format!("invalid MIME type: {mime}")));
    }
    Ok(mime)
}

fn normalize_desktop_file_id(raw: &str) -> Result<Box<str>, Error> {
    let trimmed = raw.trim();
    let stem = strip_desktop_suffix(trimmed);
    if stem.is_empty()
        || stem.len() > MAX_DESKTOP_ID_LEN
        || stem.starts_with('.')
        || stem.ends_with('.')
        || stem.contains("..")
    {
        return Err(Error::msg(format!("invalid desktop entry id: {raw}")));
    }
    let valid_chars = stem
        .bytes()
        .all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'\\' | b'=' | b';' | b'[' | b']'));
    if !valid_chars {
        return Err(Error::msg(format!("invalid desktop entry id: {raw}")));
    }
    let mut out = String::with_capacity(stem.len() + 8);
    out.push_str(stem);
    out.push_str(".desktop");
    Ok(out.into_boxed_str())
}

#[cfg(test)]
mod tests {
    use hashbrown::HashSet;

    use super::*;

    #[test]
    fn creates_mimeapps_list_and_parent_dir_when_missing() {
        let temp = tempfile::tempdir().unwrap();
        let config_home = temp.path().join("nested/config");

        set_default_in(&config_home, &[], "godot", "application/x-godot-project").unwrap();

        let path = config_home.join("mimeapps.list");
        assert!(path.is_file());
        let contents = std::fs::read_to_string(&path).unwrap();
        let parsed = MimeAppsFile::parse(&contents);
        assert_eq!(
            parsed.default_applications("application/x-godot-project"),
            vec![Box::from("godot.desktop")]
        );
        assert_eq!(
            parsed.added_associations("application/x-godot-project"),
            vec![Box::from("godot.desktop")]
        );
    }

    #[test]
    fn preserves_symlink_and_updates_target_atomically() {
        let temp = tempfile::tempdir().unwrap();
        let dotfiles = temp.path().join("dotfiles");
        let config_home = temp.path().join("config");
        std::fs::create_dir_all(&dotfiles).unwrap();
        std::fs::create_dir_all(&config_home).unwrap();

        let real_file = dotfiles.join("mimeapps.list");
        std::fs::write(
            &real_file,
            "# user comment\n[Default Applications]\ntext/plain=org.kde.kate.desktop;\n",
        )
        .unwrap();
        let link = config_home.join("mimeapps.list");
        std::os::unix::fs::symlink(&real_file, &link).unwrap();

        set_default_in(&config_home, &[], "helix", "text/plain").unwrap();

        assert!(
            link.is_symlink(),
            "symlink must not be replaced by a regular file"
        );
        assert_eq!(std::fs::read_link(&link).unwrap(), real_file);
        let updated = std::fs::read_to_string(&real_file).unwrap();
        assert!(updated.contains("# user comment"));
        let parsed = MimeAppsFile::parse(&updated);
        assert_eq!(
            parsed.default_applications("text/plain"),
            vec![
                Box::from("helix.desktop"),
                Box::from("org.kde.kate.desktop")
            ]
        );
    }

    #[test]
    fn rejects_dangling_symlink_without_overwriting() {
        let temp = tempfile::tempdir().unwrap();
        let config_home = temp.path().join("config");
        std::fs::create_dir_all(&config_home).unwrap();

        let missing_target = temp.path().join("does-not-exist/mimeapps.list");
        let link = config_home.join("mimeapps.list");
        std::os::unix::fs::symlink(&missing_target, &link).unwrap();

        let err = set_default_in(&config_home, &[], "godot", "text/plain").unwrap_err();
        assert!(err.to_string().contains("dangling symlink"));
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_link(&link).unwrap(), missing_target);
        assert!(!missing_target.exists());
    }

    #[test]
    fn rejects_invalid_mime_and_desktop_id_injection() {
        let temp = tempfile::tempdir().unwrap();
        let config_home = temp.path().join("config");

        let bad_mimes = [
            "",
            "   ",
            "textplain",
            "text/plain/extra",
            "text/plain\n[Default Applications]\nfoo/bar=evil.desktop",
            "text/plain=evil",
            "text/plain;evil",
            "#comment/type",
            "[section]/type",
        ];
        for mime in bad_mimes {
            assert!(
                set_default_in(&config_home, &[], "godot", mime).is_err(),
                "expected invalid MIME to fail: {mime:?}"
            );
        }

        let bad_ids = [
            "",
            "   ",
            "../evil",
            "foo/bar",
            "foo\\bar",
            "evil=1",
            "evil;other",
            "evil\nline",
            "[section]",
            ".hidden",
        ];
        for id in bad_ids {
            assert!(
                set_default_in(&config_home, &[], id, "text/plain").is_err(),
                "expected invalid desktop id to fail: {id:?}"
            );
        }

        assert!(
            !config_home.join("mimeapps.list").exists(),
            "rejected calls must never create mimeapps.list"
        );
    }

    #[test]
    fn updates_existing_desktop_override_without_creating_new_desktop_files() {
        let temp = tempfile::tempdir().unwrap();
        let config_home = temp.path().join("config");
        std::fs::create_dir_all(&config_home).unwrap();

        let desktops = parse_current_desktops("KDE:GNOME");

        // kde-mimeapps.list overrides text/plain, gnome-mimeapps.list does not exist.
        let kde_file = config_home.join("kde-mimeapps.list");
        std::fs::write(
            &kde_file,
            "[Default Applications]\ntext/plain=org.kde.kate.desktop;\nimage/png=gwenview.desktop;\n",
        )
        .unwrap();

        set_default_in(&config_home, &desktops, "helix", "text/plain").unwrap();

        // Main mimeapps.list updated.
        let main = MimeAppsFile::parse(
            &std::fs::read_to_string(config_home.join("mimeapps.list")).unwrap(),
        );
        assert_eq!(
            main.default_applications("text/plain"),
            vec![Box::from("helix.desktop")]
        );

        // Existing kde-mimeapps.list updated for text/plain only, preserving image/png.
        let kde = MimeAppsFile::parse(&std::fs::read_to_string(&kde_file).unwrap());
        assert_eq!(
            kde.default_applications("text/plain"),
            vec![
                Box::from("helix.desktop"),
                Box::from("org.kde.kate.desktop")
            ]
        );
        assert_eq!(
            kde.default_applications("image/png"),
            vec![Box::from("gwenview.desktop")]
        );

        // Non-existent gnome-mimeapps.list was NOT created.
        assert!(!config_home.join("gnome-mimeapps.list").exists());

        // Setting a different MIME type not mentioned in kde-mimeapps.list leaves kde-mimeapps.list untouched.
        let kde_before = std::fs::read_to_string(&kde_file).unwrap();
        set_default_in(&config_home, &desktops, "vlc", "video/mp4").unwrap();
        assert_eq!(std::fs::read_to_string(&kde_file).unwrap(), kde_before);
    }

    #[test]
    fn lookup_respects_xdg_precedence_and_skips_missing_desktop_entries() {
        let temp = tempfile::tempdir().unwrap();
        let user_cfg = temp.path().join("user-config");
        let sys_cfg = temp.path().join("sys-config");
        let user_data = temp.path().join("user-data");
        let sys_data = temp.path().join("sys-data");
        std::fs::create_dir_all(&user_cfg).unwrap();
        std::fs::create_dir_all(&sys_cfg).unwrap();
        std::fs::create_dir_all(user_data.join("applications")).unwrap();
        std::fs::create_dir_all(sys_data.join("applications")).unwrap();

        // Desktop-specific user config lists an uninstalled app first, then an installed fallback.
        std::fs::write(
            user_cfg.join("kde-mimeapps.list"),
            "[Default Applications]\ntext/plain=gone.desktop;kate.desktop;\n",
        )
        .unwrap();
        // Generic user config sets text/plain and image/png.
        std::fs::write(
            user_cfg.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=gedit.desktop;\nimage/png=gwenview.desktop;\n",
        )
        .unwrap();
        // System data dir sets video/mp4.
        std::fs::write(
            sys_data.join("applications/mimeapps.list"),
            "[Default Applications]\nvideo/mp4=mpv.desktop;\n",
        )
        .unwrap();

        let defaults = MimeDefaults::load_from_dirs(
            &[user_cfg, sys_cfg],
            &[user_data, sys_data],
            &parse_current_desktops("KDE"),
        );

        let installed: HashSet<Box<str>> = [
            Box::from("kate"),
            Box::from("gedit"),
            Box::from("gwenview"),
            Box::from("mpv"),
        ]
        .into_iter()
        .collect();

        // Skips missing `gone.desktop` and resolves to `kate` from kde-mimeapps.list (beats gedit).
        assert_eq!(
            defaults
                .default_for("text/plain", |id| installed.contains(id))
                .as_deref(),
            Some("kate")
        );
        assert_eq!(
            defaults
                .default_for("image/png", |id| installed.contains(id))
                .as_deref(),
            Some("gwenview")
        );
        assert_eq!(
            defaults
                .default_for("video/mp4", |id| installed.contains(id))
                .as_deref(),
            Some("mpv")
        );
        assert_eq!(
            defaults.default_for("audio/ogg", |id| installed.contains(id)),
            None
        );
    }

    #[test]
    fn handles_duplicate_sections_and_duplicate_keys_cleanly() {
        let input = "\
# header comment
[Default Applications]
text/plain=first.desktop;
image/png=viewer.desktop;
text/plain=second.desktop;

[Default Applications]
text/plain=third.desktop;
video/mp4=mpv.desktop;
";
        let mut parsed = MimeAppsFile::parse(input);
        parsed.set_default("text/plain", "helix").unwrap();
        let rendered = parsed.render();

        let text_plain_lines = rendered
            .lines()
            .filter(|line| line.starts_with("text/plain="))
            .count();
        // One in [Default Applications] and one in [Added Associations].
        assert_eq!(text_plain_lines, 2);

        let reparsed = MimeAppsFile::parse(&rendered);
        assert_eq!(
            reparsed.default_applications("text/plain"),
            vec![
                Box::from("helix.desktop"),
                Box::from("first.desktop"),
                Box::from("second.desktop"),
                Box::from("third.desktop"),
            ]
        );
        assert_eq!(
            reparsed.default_applications("image/png"),
            vec![Box::from("viewer.desktop")]
        );
        assert_eq!(
            reparsed.default_applications("video/mp4"),
            vec![Box::from("mpv.desktop")]
        );
        assert!(rendered.contains("# header comment"));
    }

    #[test]
    fn removes_empty_key_from_removed_associations() {
        let input = "\
[Removed Associations]
text/plain=godot.desktop;
image/png=gimp.desktop;
";
        let mut parsed = MimeAppsFile::parse(input);
        parsed.set_default("text/plain", "godot").unwrap();
        let rendered = parsed.render();

        let reparsed = MimeAppsFile::parse(&rendered);
        assert!(reparsed.removed_associations("text/plain").is_empty());
        assert_eq!(
            reparsed.removed_associations("image/png"),
            vec![Box::from("gimp.desktop")]
        );
        assert!(
            !rendered.contains("text/plain=\n"),
            "empty key must be pruned rather than written empty"
        );
    }

    #[cfg(unix)]
    #[test]
    fn preserves_unix_file_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let temp = tempfile::tempdir().unwrap();
        let config_home = temp.path().join("config");
        std::fs::create_dir_all(&config_home).unwrap();

        let path = config_home.join("mimeapps.list");
        std::fs::write(&path, "[Default Applications]\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

        set_default_in(&config_home, &[], "godot", "text/plain").unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn read_only_target_fails_cleanly_leaving_original_intact() {
        use std::os::unix::fs::PermissionsExt as _;

        let temp = tempfile::tempdir().unwrap();
        let config_home = temp.path().join("config");
        std::fs::create_dir_all(&config_home).unwrap();

        let path = config_home.join("mimeapps.list");
        let original = "[Default Applications]\ntext/plain=kate.desktop;\n";
        std::fs::write(&path, original).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();

        let err = set_default_in(&config_home, &[], "helix", "text/plain").unwrap_err();
        assert!(err.to_string().contains("read-only"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

        // Restore write bit so tempdir cleanup succeeds cleanly everywhere.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn arb_mime() -> impl Strategy<Value = String> {
            ("[a-z][a-z0-9.+-]{0,12}", "[a-z][a-z0-9.+-]{0,16}")
                .prop_map(|(major, minor)| format!("{major}/{minor}"))
        }

        fn arb_desktop_id() -> impl Strategy<Value = String> {
            "[a-zA-Z0-9][a-zA-Z0-9_-]{0,16}(\\.[a-zA-Z0-9_-]{1,10}){0,2}"
        }

        fn arb_desktop_file_list() -> impl Strategy<Value = Vec<String>> {
            prop::collection::vec(
                arb_desktop_id().prop_map(|id| format!("{id}.desktop")),
                1..=4,
            )
        }

        fn arb_comment() -> impl Strategy<Value = String> {
            "[a-zA-Z0-9 _.:/-]{0,30}".prop_map(|text| format!("# {text}"))
        }

        fn arb_mimeapps_doc() -> impl Strategy<Value = (String, Vec<String>, Vec<(String, String)>)>
        {
            (
                prop::collection::vec(arb_comment(), 0..=3),
                prop::collection::vec((arb_mime(), arb_desktop_file_list()), 0..=4),
                prop::collection::vec((arb_mime(), arb_desktop_file_list()), 0..=4),
                prop::collection::vec((arb_mime(), arb_desktop_file_list()), 0..=4),
                prop::collection::vec(
                    ("[a-zA-Z][a-zA-Z0-9_-]{0,10}", "[a-zA-Z0-9._-]{1,12}"),
                    0..=3,
                ),
            )
                .prop_map(|(comments, defaults, added, removed, custom)| {
                    let mut out = String::new();
                    for comment in &comments {
                        out.push_str(comment);
                        out.push('\n');
                    }
                    if !defaults.is_empty() {
                        out.push_str("[Default Applications]\n");
                        for (mime, apps) in &defaults {
                            out.push_str(mime);
                            out.push('=');
                            for app in apps {
                                out.push_str(app);
                                out.push(';');
                            }
                            out.push('\n');
                        }
                        out.push('\n');
                    }
                    if !added.is_empty() {
                        out.push_str("[Added Associations]\n");
                        for (mime, apps) in &added {
                            out.push_str(mime);
                            out.push('=');
                            for app in apps {
                                out.push_str(app);
                                out.push(';');
                            }
                            out.push('\n');
                        }
                        out.push('\n');
                    }
                    if !removed.is_empty() {
                        out.push_str("[Removed Associations]\n");
                        for (mime, apps) in &removed {
                            out.push_str(mime);
                            out.push('=');
                            for app in apps {
                                out.push_str(app);
                                out.push(';');
                            }
                            out.push('\n');
                        }
                        out.push('\n');
                    }
                    if !custom.is_empty() {
                        out.push_str("[X-Custom-Section]\n");
                        for (k, v) in &custom {
                            out.push_str(k);
                            out.push('=');
                            out.push_str(v);
                            out.push('\n');
                        }
                    }
                    (out, comments, custom)
                })
        }

        proptest! {
            #[test]
            fn parse_never_panics_on_arbitrary_input(raw in ".*") {
                let parsed = MimeAppsFile::parse(&raw);
                let _ = parsed.render();
            }

            #[test]
            fn parse_and_render_exact_roundtrip((doc, _, _) in arb_mimeapps_doc()) {
                let parsed = MimeAppsFile::parse(&doc);
                prop_assert_eq!(parsed.render(), doc);
            }

            #[test]
            fn set_default_always_makes_app_first_in_default_applications(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut file = MimeAppsFile::parse(&doc);
                file.set_default(&mime, &desktop_id).unwrap();
                let expected = format!("{desktop_id}.desktop");
                let defaults = file.default_applications(&mime);
                prop_assert_eq!(defaults.first().map(Box::as_ref), Some(expected.as_str()));
            }

            #[test]
            fn set_default_always_makes_app_first_in_added_associations(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut file = MimeAppsFile::parse(&doc);
                file.set_default(&mime, &desktop_id).unwrap();
                let expected = format!("{desktop_id}.desktop");
                let added = file.added_associations(&mime);
                prop_assert_eq!(added.first().map(Box::as_ref), Some(expected.as_str()));
            }

            #[test]
            fn set_default_removes_app_from_removed_associations(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut file = MimeAppsFile::parse(&doc);
                file.set_default(&mime, &desktop_id).unwrap();
                let expected = format!("{desktop_id}.desktop");
                prop_assert!(
                    !file
                        .removed_associations(&mime)
                        .iter()
                        .any(|entry| entry.as_ref() == expected.as_str())
                );
            }

            #[test]
            fn set_default_is_idempotent(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut once = MimeAppsFile::parse(&doc);
                once.set_default(&mime, &desktop_id).unwrap();
                let rendered_once = once.render();

                let mut twice = MimeAppsFile::parse(&rendered_once);
                twice.set_default(&mime, &desktop_id).unwrap();
                prop_assert_eq!(twice.render(), rendered_once);
            }

            #[test]
            fn set_default_never_duplicates_entries_in_modified_lists(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut file = MimeAppsFile::parse(&doc);
                file.set_default(&mime, &desktop_id).unwrap();
                let reparsed = MimeAppsFile::parse(&file.render());

                for section in [DEFAULT_APPLICATIONS, ADDED_ASSOCIATIONS, REMOVED_ASSOCIATIONS] {
                    let mut current: Option<&str> = None;
                    for line in &reparsed.lines {
                        match line {
                            Line::Section { name, .. } => current = Some(name.as_str()),
                            Line::Entry { key, value, .. }
                                if current == Some(section) && key == &mime =>
                            {
                                let items: Vec<&str> = parse_semicolon_list(value).collect();
                                let unique: HashSet<&str> = items.iter().copied().collect();
                                prop_assert_eq!(items.len(), unique.len());
                            }
                            _ => {}
                        }
                    }
                }
            }

            #[test]
            fn set_default_preserves_other_mime_types_verbatim(
                (doc, _, _) in arb_mimeapps_doc(),
                target_mime in arb_mime(),
                other_mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                prop_assume!(target_mime != other_mime);
                let before = MimeAppsFile::parse(&doc);
                let before_def = before.default_applications(&other_mime);
                let before_add = before.added_associations(&other_mime);
                let before_rem = before.removed_associations(&other_mime);

                let mut after = before;
                after.set_default(&target_mime, &desktop_id).unwrap();
                let reparsed = MimeAppsFile::parse(&after.render());

                prop_assert_eq!(reparsed.default_applications(&other_mime), before_def);
                prop_assert_eq!(reparsed.added_associations(&other_mime), before_add);
                prop_assert_eq!(reparsed.removed_associations(&other_mime), before_rem);
            }

            #[test]
            fn set_default_preserves_comments_and_unknown_sections(
                (doc, comments, custom) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut file = MimeAppsFile::parse(&doc);
                file.set_default(&mime, &desktop_id).unwrap();
                let rendered = file.render();

                for comment in &comments {
                    prop_assert!(rendered.lines().any(|line| line == comment));
                }
                if !custom.is_empty() {
                    prop_assert!(rendered.lines().any(|line| line == "[X-Custom-Section]"));
                    for (k, v) in &custom {
                        let expected = format!("{k}={v}");
                        prop_assert!(rendered.lines().any(|line| line == expected));
                    }
                }
            }

            #[test]
            fn set_default_preserves_previous_defaults_as_fallbacks(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let before = MimeAppsFile::parse(&doc);
                let expected = format!("{desktop_id}.desktop");
                let prior_others: Vec<Box<str>> = before
                    .default_applications(&mime)
                    .into_iter()
                    .filter(|entry| entry.as_ref() != expected.as_str())
                    .collect();

                let mut after = before;
                after.set_default(&mime, &desktop_id).unwrap();
                let after_rest: Vec<Box<str>> = after
                    .default_applications(&mime)
                    .into_iter()
                    .skip(1)
                    .collect();

                prop_assert_eq!(after_rest, prior_others);
            }

            #[test]
            fn set_default_output_reparses_identically(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
            ) {
                let mut file = MimeAppsFile::parse(&doc);
                file.set_default(&mime, &desktop_id).unwrap();
                let reparsed = MimeAppsFile::parse(&file.render());

                prop_assert_eq!(
                    reparsed.default_applications(&mime),
                    file.default_applications(&mime)
                );
                prop_assert_eq!(
                    reparsed.added_associations(&mime),
                    file.added_associations(&mime)
                );
                prop_assert_eq!(
                    reparsed.removed_associations(&mime),
                    file.removed_associations(&mime)
                );
            }

            #[test]
            fn set_default_on_disk_resolves_as_active_default(
                (doc, _, _) in arb_mimeapps_doc(),
                mime in arb_mime(),
                desktop_id in arb_desktop_id(),
                desktop_env in prop_oneof![Just(""), Just("KDE"), Just("ubuntu:GNOME")],
            ) {
                let temp = tempfile::tempdir().unwrap();
                let config_home = temp.path().join("config");
                std::fs::create_dir_all(&config_home).unwrap();
                std::fs::write(config_home.join("mimeapps.list"), &doc).unwrap();

                let desktops = parse_current_desktops(desktop_env);
                set_default_in(&config_home, &desktops, &desktop_id, &mime).unwrap();

                let defaults = MimeDefaults::load_from_dirs(&[config_home], &[], &desktops);
                let mut installed: HashSet<Box<str>> = HashSet::new();
                installed.insert(Box::from(desktop_id.as_str()));

                let resolved = defaults.default_for(&mime, |id| installed.contains(id));
                prop_assert_eq!(resolved.as_deref(), Some(desktop_id.as_str()));
            }
        }
    }
}
