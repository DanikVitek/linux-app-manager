//! Command-line argument parsing for standalone bundle installation.

use std::env;
use std::path::Path;

/// Parse command-line arguments (excluding `argv[0]`) for an install target path.
///
/// Supported forms:
/// - `--install <path>`
/// - `-i <path>`
/// - `--install=<path>`
/// - a single positional `<path>` (used by Freedesktop `Exec=... %f` Open-With)
/// - `-- <path>` (positional path even if it starts with `-`)
///
/// Unknown flags and empty/whitespace-only arguments are ignored cleanly.
/// Explicit `--install` / `-i` flags take precedence over positional arguments.
pub fn parse_launch_install_target<I, S>(args: I) -> Option<Box<str>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    let mut explicit: Option<Box<str>> = None;
    let mut positional: Option<Box<str>> = None;
    let mut after_double_dash = false;

    while let Some(raw) = iter.next() {
        let arg = raw.as_ref();
        if arg.is_empty() {
            continue;
        }
        if after_double_dash {
            if positional.is_none() && !arg.trim().is_empty() {
                positional = Some(arg.into());
            }
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            continue;
        }
        if arg == "--install" || arg == "-i" {
            if let Some(value) = iter.next() {
                let path = value.as_ref();
                if !path.trim().is_empty() {
                    explicit = Some(path.into());
                }
            }
            continue;
        }
        if let Some(path) = arg.strip_prefix("--install=") {
            if !path.trim().is_empty() {
                explicit = Some(path.into());
            }
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        if positional.is_none() && !arg.trim().is_empty() {
            positional = Some(arg.into());
        }
    }

    explicit.or(positional)
}

/// Resolve a relative CLI path against `cwd` while leaving absolute paths unchanged.
pub fn resolve_cli_path(raw: Box<str>, cwd: Option<&Path>) -> Box<str> {
    let path = Path::new(raw.as_ref());
    if path.is_absolute() {
        return raw;
    }
    match cwd {
        Some(dir) => dir.join(path).to_string_lossy().into(),
        None => raw,
    }
}

/// Parse and resolve the launch install target from the current process arguments.
pub fn launch_install_target_from_env() -> Option<Box<str>> {
    let raw = parse_launch_install_target(env::args().skip(1))?;
    let cwd = env::current_dir().ok();
    Some(resolve_cli_path(raw, cwd.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_args_returns_none() {
        let args: [&str; 0] = [];
        assert_eq!(parse_launch_install_target(args), None);
    }

    #[test]
    fn parses_long_install_flag() {
        let target = parse_launch_install_target(["--install", "/tmp/my app.AppImage"]);
        assert_eq!(target.as_deref(), Some("/tmp/my app.AppImage"));
    }

    #[test]
    fn parses_short_install_flag() {
        let target = parse_launch_install_target(["-i", "/tmp/bundle.tar.gz"]);
        assert_eq!(target.as_deref(), Some("/tmp/bundle.tar.gz"));
    }

    #[test]
    fn parses_equals_install_flag() {
        let target = parse_launch_install_target(["--install=/tmp/archive.zip"]);
        assert_eq!(target.as_deref(), Some("/tmp/archive.zip"));
    }

    #[test]
    fn parses_single_positional_path() {
        let target = parse_launch_install_target(["/home/user/Downloads/App.AppImage"]);
        assert_eq!(target.as_deref(), Some("/home/user/Downloads/App.AppImage"));
    }

    #[test]
    fn ignores_unknown_flags_and_empty_args() {
        let target = parse_launch_install_target(["", "   ", "--verbose", "-x", "--foo=bar"]);
        assert_eq!(target, None);
    }

    #[test]
    fn missing_value_after_install_flag_returns_none() {
        assert_eq!(parse_launch_install_target(["--install"]), None);
        assert_eq!(parse_launch_install_target(["-i"]), None);
        assert_eq!(parse_launch_install_target(["--install="]), None);
    }

    #[test]
    fn double_dash_allows_leading_dash_filename() {
        let target = parse_launch_install_target(["--", "-weird.AppImage"]);
        assert_eq!(target.as_deref(), Some("-weird.AppImage"));
    }

    #[test]
    fn explicit_install_overrides_earlier_positional() {
        let target = parse_launch_install_target([
            "/tmp/first.AppImage",
            "--install",
            "/tmp/explicit.AppImage",
        ]);
        assert_eq!(target.as_deref(), Some("/tmp/explicit.AppImage"));
    }

    #[test]
    fn resolves_relative_paths_against_cwd() {
        let cwd = Path::new("/home/user/Downloads");
        assert_eq!(
            resolve_cli_path("app.AppImage".into(), Some(cwd)).as_ref(),
            "/home/user/Downloads/app.AppImage"
        );
        assert_eq!(
            resolve_cli_path("/opt/app.AppImage".into(), Some(cwd)).as_ref(),
            "/opt/app.AppImage"
        );
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn non_empty_path_strategy() -> impl Strategy<Value = String> {
            "[A-Za-z0-9_/][A-Za-z0-9_ ./-]{0,40}"
                .prop_filter("must contain non-whitespace", |s| !s.trim().is_empty())
        }

        fn unknown_flag_strategy() -> impl Strategy<Value = String> {
            prop_oneof![
                "--[a-z][a-z0-9-]{1,12}".prop_filter("not --install", |flag| flag != "--install"),
                "-[a-hj-z]",
                "--[a-z][a-z0-9-]{1,10}=[a-z0-9]{1,8}"
                    .prop_filter("not --install=", |flag| !flag.starts_with("--install=")),
            ]
        }

        proptest! {
            #[test]
            fn parse_never_panics_on_arbitrary_args(
                args in prop::collection::vec(".*", 0..12)
            ) {
                let _ = parse_launch_install_target(&args);
            }

            #[test]
            fn long_install_flag_returns_target_path(path in non_empty_path_strategy()) {
                let parsed = parse_launch_install_target(["--install", path.as_str()]);
                prop_assert_eq!(parsed.as_deref(), Some(path.as_str()));
            }

            #[test]
            fn short_install_flag_returns_target_path(path in non_empty_path_strategy()) {
                let parsed = parse_launch_install_target(["-i", path.as_str()]);
                prop_assert_eq!(parsed.as_deref(), Some(path.as_str()));
            }

            #[test]
            fn equals_install_flag_returns_target_path(path in non_empty_path_strategy()) {
                let arg = format!("--install={path}");
                let parsed = parse_launch_install_target([arg.as_str()]);
                prop_assert_eq!(parsed.as_deref(), Some(path.as_str()));
            }

            #[test]
            fn positional_path_returns_target_path(path in non_empty_path_strategy()) {
                let parsed = parse_launch_install_target([path.as_str()]);
                prop_assert_eq!(parsed.as_deref(), Some(path.as_str()));
            }

            #[test]
            fn unknown_flags_only_returns_none(
                flags in prop::collection::vec(unknown_flag_strategy(), 0..8)
            ) {
                prop_assert_eq!(parse_launch_install_target(&flags), None);
            }

            #[test]
            fn unknown_flags_before_install_are_ignored(
                flags in prop::collection::vec(unknown_flag_strategy(), 0..6),
                path in non_empty_path_strategy(),
            ) {
                let mut args = flags;
                args.push("--install".to_owned());
                args.push(path.clone());
                let parsed = parse_launch_install_target(&args);
                prop_assert_eq!(parsed.as_deref(), Some(path.as_str()));
            }
        }
    }
}
