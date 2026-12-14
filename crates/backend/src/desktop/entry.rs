//! Minimal parser for the freedesktop.org desktop entry format.

use core::hash::Hash;
use core::ops::Range;
use std::collections::BTreeMap;
use std::io;
use std::path::{
    Path,
    PathBuf,
};
use std::sync::Arc;

use api_types::{
    Category,
    IndexSet,
};
use tokio::fs;

/// A parsed desktop file: groups of key/value pairs.
#[derive(Debug, Clone, Default)]
pub struct DesktopFile {
    groups: BTreeMap<String, BTreeMap<String, String>>,
}

/// The fields of a `.desktop` entry relevant to the app manager.
#[derive(Debug, Clone)]
pub struct DesktopEntry {
    pub path: PathBuf,
    /// Desktop file id: the relative path with `/` replaced by `-`.
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub generic_name: Option<Arc<str>>,
    pub comment: Option<Arc<str>>,
    pub icon: Option<Arc<str>>,
    pub exec: Option<Arc<str>>,
    pub categories: IndexSet<Category>,
    pub mime_types: IndexSet<Arc<str>>,
    pub terminal: bool,
    pub startup_wm_class: Option<Arc<str>>,
    pub no_display: bool,
    pub hidden: bool,
    pub version: Option<Arc<str>>,
    pub flatpak: bool,
}

impl DesktopFile {
    /// Parse a desktop file.
    pub fn parse(input: &str) -> Self {
        let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut current: Option<String> = None;
        for raw in input.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(group) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                groups.entry(group.to_owned()).or_default();
                current = Some(group.to_owned());
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let Some(group) = current.as_deref() else {
                continue;
            };
            if let Some(entries) = groups.get_mut(group) {
                entries.insert(key.trim().to_owned(), unescape(value.trim()));
            }
        }
        Self { groups }
    }

    /// Read and parse a desktop file.
    pub async fn from_path(path: &Path) -> io::Result<Self> {
        Ok(Self::parse(&fs::read_to_string(path).await?))
    }

    /// Value of `key` in `group`.
    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        self.groups.get(group)?.get(key).map(String::as_str)
    }

    /// Set `key` in `group`, creating the group if needed.
    pub fn set(&mut self, group: &str, key: &str, value: &str) {
        self.groups
            .entry(group.to_owned())
            .or_default()
            .insert(key.to_owned(), value.to_owned());
    }

    /// Remove `key` from `group`.
    pub fn remove(&mut self, group: &str, key: &str) {
        if let Some(entries) = self.groups.get_mut(group) {
            entries.remove(key);
        }
    }

    /// Remove localized variants `key[...]` from `group`.
    pub fn remove_localized(&mut self, group: &str, key: &str) {
        if let Some(entries) = self.groups.get_mut(group) {
            entries.retain(|existing, _| {
                !existing
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with('[') && rest.ends_with(']'))
            });
        }
    }

    /// The group names present in the file.
    pub fn group_names(&self) -> impl Iterator<Item = &str> {
        self.groups.keys().map(String::as_str)
    }

    /// Serialize back to desktop file syntax.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (group, entries) in &self.groups {
            out.push('[');
            out.push_str(group);
            out.push_str("]\n");
            for (key, value) in entries {
                out.push_str(key);
                out.push('=');
                out.push_str(&escape_value(value));
                out.push('\n');
            }
            out.push('\n');
        }
        out
    }
}

impl DesktopEntry {
    /// Build an entry from a desktop file, resolving localized names.
    pub async fn from_file(path: &Path, id: Arc<str>, locale: Option<&str>) -> crate::Result<Self> {
        let file = DesktopFile::from_path(path).await?;
        let entry_type = file.get("Desktop Entry", "Type");
        if entry_type.is_some_and(|kind| kind != "Application") {
            return Err(crate::Error::Desktop(
                format!("{} is not an application entry", path.display()).into(),
            ));
        }
        let name = localized(&file, "Desktop Entry", "Name", locale)
            .unwrap_or("Unnamed application")
            .into();
        let categories = list_value(file.get("Desktop Entry", "Categories"));
        let mime_types = list_value(file.get("Desktop Entry", "MimeType"));
        Ok(Self {
            path: path.to_path_buf(),
            id,
            name,
            generic_name: localized(&file, "Desktop Entry", "GenericName", locale).map(Into::into),
            comment: localized(&file, "Desktop Entry", "Comment", locale).map(Into::into),
            icon: file.get("Desktop Entry", "Icon").map(Into::into),
            exec: file.get("Desktop Entry", "Exec").map(Into::into),
            categories,
            mime_types,
            terminal: is_true(file.get("Desktop Entry", "Terminal")),
            startup_wm_class: file.get("Desktop Entry", "StartupWMClass").map(Into::into),
            no_display: is_true(file.get("Desktop Entry", "NoDisplay")),
            hidden: is_true(file.get("Desktop Entry", "Hidden")),
            version: file
                .get("Desktop Entry", "X-AppImage-Version")
                .or_else(|| file.get("Desktop Entry", "X-Flatpak-Version"))
                .or_else(|| file.get("Desktop Entry", "X-Version"))
                .map(Into::into),
            flatpak: file.get("Desktop Entry", "X-Flatpak").is_some(),
        })
    }
}

/// Look up a localized key such as `Name[uk_UA]`, falling back to `Name`.
pub fn localized<'f>(
    file: &'f DesktopFile,
    group: &str,
    key: &str,
    locale: Option<&str>,
) -> Option<&'f str> {
    if let Some(locale) = locale {
        for candidate in locale_candidates(locale) {
            let localized_key = format!("{key}[{candidate}]");
            if let value @ Some(_) = file.get(group, &localized_key) {
                return value;
            }
        }
    }
    file.get(group, key)
}

/// Candidate locale spellings, most specific first.
fn locale_candidates(locale: &str) -> Vec<Box<str>> {
    let without_encoding: &str = locale.split('.').next().unwrap_or(locale);
    let normalized = without_encoding.replace('-', "_");
    let mut candidates: Vec<Box<str>> = Vec::with_capacity(3);
    let (base, modifier) = match normalized.split_once('@') {
        Some((base, modifier)) => (base, Some(modifier)),
        None => (normalized.as_str(), None),
    };
    let language = base.split('_').next().unwrap_or(base);
    let lang = (base != language).then(|| Box::from(language));
    let with_modifier = modifier.map(|m| format!("{language}@{m}").into_boxed_str());
    candidates.push(normalized.into_boxed_str());
    if let Some(lang) = lang {
        candidates.push(lang);
    }
    if let Some(with_modifier) = with_modifier {
        candidates.push(with_modifier);
    }
    candidates
}

fn is_true(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Split a semicolon-separated desktop value into a deduplicated, insertion-ordered set.
pub fn list_value<S>(value: Option<&str>) -> IndexSet<S>
where
    S: for<'a> From<&'a str> + Eq + Hash,
{
    let parts = value.unwrap_or_default();
    let mut out: IndexSet<S> = IndexSet::new();
    for part in parts.split(';') {
        let part = part.trim();
        if !part.is_empty() {
            out.insert(S::from(part));
        }
    }
    out
}

/// Unescape a desktop entry value.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Escape a desktop entry value.
pub(crate) fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let len = value.len();
    for (idx, ch) in value.char_indices() {
        let is_edge = idx == 0 || idx + ch.len_utf8() == len;
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            ' ' if is_edge => out.push_str("\\s"),
            other => out.push(other),
        }
    }
    out
}

/// Tokenize an `Exec` value, returning byte spans and unquoted tokens.
pub fn exec_tokens(exec: &str) -> Vec<(Range<usize>, String)> {
    let mut tokens = Vec::new();
    let mut chars = exec.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        if ch.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        let mut token = String::new();
        let mut quoted = false;
        let mut end = start;
        while let Some(&(idx, ch)) = chars.peek() {
            if quoted {
                chars.next();
                end = idx + ch.len_utf8();
                match ch {
                    '"' => quoted = false,
                    '\\' => {
                        if let Some((next_idx, next_ch)) = chars.next() {
                            end = next_idx + next_ch.len_utf8();
                            token.push(next_ch);
                        }
                    }
                    _ => token.push(ch),
                }
            } else if ch == '"' {
                chars.next();
                end = idx + ch.len_utf8();
                quoted = true;
            } else if ch.is_ascii_whitespace() {
                break;
            } else if ch == '\\' {
                chars.next();
                end = idx + ch.len_utf8();
                if let Some((next_idx, next_ch)) = chars.next() {
                    end = next_idx + next_ch.len_utf8();
                    token.push(next_ch);
                }
            } else {
                chars.next();
                end = idx + ch.len_utf8();
                token.push(ch);
            }
        }
        tokens.push((start..end, token));
    }
    tokens
}

/// The program a desktop entry executes, skipping `env` assignments.
pub fn exec_program(exec: &str) -> Option<Arc<str>> {
    let tokens = exec_tokens(exec);
    let mut iter = tokens.iter().map(|(_, token)| token.as_str());
    let mut token = iter.next()?;
    if token == "env" {
        token = iter.next()?;
        while token.contains('=') {
            token = iter.next()?;
        }
    }
    Some(token.into())
}

/// Field codes used by an `Exec` value, deduplicated in order.
pub fn field_codes(exec: &str) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for (_, token) in exec_tokens(exec) {
        let mut chars = token.chars();
        if chars.next() != Some('%') {
            continue;
        }
        let Some(code) = chars.next() else {
            continue;
        };
        if chars.next().is_some() || code == '%' {
            continue;
        }
        let code = format!("%{code}");
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// Replace the executed program while keeping arguments and field codes.
pub fn rewrite_exec(exec: &str, program: &str) -> String {
    let tokens = exec_tokens(exec);
    let mut target = None;
    let mut index = 0;
    if tokens.first().is_some_and(|(_, token)| token == "env") {
        index = 1;
        while let Some((_, token)) = tokens.get(index) {
            if token.contains('=') {
                index += 1;
            } else {
                break;
            }
        }
    }
    if let Some((span, _)) = tokens.get(index) {
        target = Some(span.clone());
    }
    let quoted = quote_exec_arg(program);
    match target {
        Some(span) => format!("{}{}{}", &exec[..span.start], quoted, &exec[span.end..]),
        None => quoted,
    }
}

/// Quote a single `Exec` argument.
pub fn quote_exec_arg(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '\\' | '$' | '`'))
    {
        return arg.to_owned();
    }
    let mut out = String::from("\"");
    for ch in arg.chars() {
        match ch {
            '"' | '\\' | '$' | '`' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[Desktop Entry]
Type=Application
Name=Example
Name[uk]=Приклад
Comment=A test application
Exec=env FOO=bar /opt/example/bin/example %U
Icon=example
Categories=Development;IDE;
MimeType=x-scheme-handler/example;text/plain;
NoDisplay=false
"#;

    #[test]
    fn parses_groups_and_values() {
        let file = DesktopFile::parse(SAMPLE);
        assert_eq!(file.get("Desktop Entry", "Name"), Some("Example"));
        assert_eq!(
            file.get("Desktop Entry", "Categories"),
            Some("Development;IDE;")
        );
    }

    #[test]
    fn resolves_localized_names() {
        let file = DesktopFile::parse(SAMPLE);
        assert_eq!(
            localized(&file, "Desktop Entry", "Name", Some("uk-UA")),
            Some("Приклад")
        );
        assert_eq!(
            localized(&file, "Desktop Entry", "Name", Some("de-DE")),
            Some("Example")
        );
    }

    #[test]
    fn finds_program_after_env() {
        let exec = "env FOO=bar /opt/example/bin/example %U";
        assert_eq!(
            exec_program(exec).as_deref(),
            Some("/opt/example/bin/example")
        );
        assert_eq!(
            rewrite_exec(exec, "/home/user/.local/bin/example"),
            "env FOO=bar /home/user/.local/bin/example %U"
        );
    }

    #[test]
    fn collects_field_codes() {
        assert_eq!(field_codes("app %U %F %U %%"), vec!["%U", "%F"]);
    }

    #[test]
    fn quotes_arguments_with_spaces() {
        assert_eq!(quote_exec_arg("/home/user/my app"), "\"/home/user/my app\"");
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn group_name_strategy() -> impl Strategy<Value = String> {
            "[A-Za-z][A-Za-z0-9 ]{0,20}".prop_map(|s| s.trim().to_owned())
        }

        fn key_name_strategy() -> impl Strategy<Value = String> {
            "[A-Za-z][A-Za-z0-9-]{0,20}"
        }

        /// Desktop values with printable ASCII, Cyrillic, and escape-worthy chars.
        fn value_strategy() -> impl Strategy<Value = String> {
            "[A-Za-z0-9а-яА-ЯіїєґІЇЄҐ _/.,:;\\\\\n\t\r-]{0,40}"
        }

        proptest! {
            #[test]
            fn parse_never_panics_on_arbitrary_input(input in ".*") {
                let file = DesktopFile::parse(&input);
                let _ = file.render();
            }

            #[test]
            fn render_and_parse_roundtrip(
                entries in prop::collection::btree_map(
                    group_name_strategy(),
                    prop::collection::btree_map(key_name_strategy(), value_strategy(), 0..6),
                    0..4,
                )
            ) {
                let mut file = DesktopFile::default();
                for (group, pairs) in &entries {
                    for (key, value) in pairs {
                        file.set(group, key, value);
                    }
                }
                let reparsed = DesktopFile::parse(&file.render());
                for (group, pairs) in &entries {
                    for (key, value) in pairs {
                        prop_assert_eq!(reparsed.get(group, key), Some(value.as_str()));
                    }
                }
            }

            #[test]
            fn list_value_roundtrips_semicolon_items(
                items in prop::collection::vec("[A-Za-z0-9/_+-]{1,20}", 0..10)
            ) {
                let joined = format!("{};", items.join(";"));
                let parsed = list_value(Some(&joined));
                let expected: IndexSet<Box<str>> = items.into_iter().map(Into::into).collect();
                prop_assert_eq!(parsed, expected);
            }

            #[test]
            fn list_value_deduplicates_preserving_first_order(
                items in prop::collection::vec("[A-Za-z0-9/_+-]{1,8}", 1..10)
            ) {
                let doubled: Vec<String> = items.iter().chain(items.iter()).cloned().collect();
                let joined = format!("{};", doubled.join(";"));
                let parsed = list_value(Some(&joined));
                let expected_order: Vec<Box<str>> = {
                    let mut seen: IndexSet<Box<str>> = IndexSet::new();
                    for item in items {
                        seen.insert(item.into());
                    }
                    seen.into_iter().collect()
                };
                let actual_order: Vec<Box<str>> = parsed.into_iter().collect();
                prop_assert_eq!(actual_order, expected_order);
            }

            #[test]
            fn quote_exec_arg_roundtrips_through_exec_tokens(arg in ".*") {
                let quoted = quote_exec_arg(&arg);
                let tokens = exec_tokens(&quoted);
                prop_assert_eq!(tokens.len(), 1);
                prop_assert_eq!(&tokens[0].1, &arg);
            }

            #[test]
            fn rewrite_exec_replaces_program(
                env_vars in prop::collection::vec(("[A-Z]{1,6}", "[a-z0-9]{1,8}"), 0..3),
                old_prog in "/[a-z0-9_/-]{1,20}",
                new_prog in "/[a-z0-9 _/-]{1,20}",
                codes in prop::collection::vec(prop_oneof![Just("%U"), Just("%F"), Just("%u"), Just("%f")], 0..3),
            ) {
                let mut parts: Vec<String> = Vec::new();
                if !env_vars.is_empty() {
                    parts.push("env".to_owned());
                    for (k, v) in env_vars {
                        parts.push(format!("{k}={v}"));
                    }
                }
                parts.push(quote_exec_arg(&old_prog));
                for code in &codes {
                    parts.push((*code).to_owned());
                }
                let exec = parts.join(" ");
                let rewritten = rewrite_exec(&exec, &new_prog);
                let program = exec_program(&rewritten);
                prop_assert_eq!(program.as_deref(), Some(new_prog.as_str()));
            }

            #[test]
            fn rewrite_exec_preserves_field_codes(
                env_vars in prop::collection::vec(("[A-Z]{1,6}", "[a-z0-9]{1,8}"), 0..3),
                old_prog in "/[a-z0-9_/-]{1,20}",
                new_prog in "/[a-z0-9 _/-]{1,20}",
                codes in prop::collection::vec(prop_oneof![Just("%U"), Just("%F"), Just("%u"), Just("%f")], 0..3),
            ) {
                let mut parts: Vec<String> = Vec::new();
                if !env_vars.is_empty() {
                    parts.push("env".to_owned());
                    for (k, v) in env_vars {
                        parts.push(format!("{k}={v}"));
                    }
                }
                parts.push(quote_exec_arg(&old_prog));
                for code in &codes {
                    parts.push((*code).to_owned());
                }
                let exec = parts.join(" ");
                let rewritten = rewrite_exec(&exec, &new_prog);
                prop_assert_eq!(field_codes(&rewritten), field_codes(&exec));
            }

            #[test]
            fn remove_localized_strips_localized_variants(
                base in "[A-Za-z0-9 ]{1,16}",
                uk in "[A-Za-z0-9 ]{1,16}",
            ) {
                let mut file = DesktopFile::default();
                file.set("Desktop Entry", "Name", &base);
                file.set("Desktop Entry", "Name[uk]", &uk);
                file.set("Desktop Entry", "Name[uk_UA]", &uk);

                file.remove_localized("Desktop Entry", "Name");
                prop_assert_eq!(file.get("Desktop Entry", "Name[uk]"), None);
                prop_assert_eq!(file.get("Desktop Entry", "Name[uk_UA]"), None);
            }

            #[test]
            fn remove_localized_preserves_base_and_other_keys(
                base in "[A-Za-z0-9 ]{1,16}",
                uk in "[A-Za-z0-9 ]{1,16}",
                other in "[A-Za-z0-9 ]{1,16}",
            ) {
                let mut file = DesktopFile::default();
                file.set("Desktop Entry", "Name", &base);
                file.set("Desktop Entry", "Name[uk]", &uk);
                file.set("Desktop Entry", "Comment[uk]", &other);

                file.remove_localized("Desktop Entry", "Name");
                prop_assert_eq!(file.get("Desktop Entry", "Name"), Some(base.as_str()));
                prop_assert_eq!(file.get("Desktop Entry", "Comment[uk]"), Some(other.as_str()));
            }
        }
    }
}
