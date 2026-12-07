//! Read-only access to the system package managers.

use std::process::Command;

use api_types::SystemPackage;

use crate::error::Error;

/// List installed packages, optionally filtered by a search string.
pub fn list_packages(
    query: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<SystemPackage>, Error> {
    let limit = limit.unwrap_or(500);
    let mut packages: Vec<SystemPackage> = Vec::new();

    if which::which("rpm").is_ok() {
        let manager = if which::which("dnf").is_ok() {
            "dnf"
        } else if which::which("zypper").is_ok() {
            "zypper"
        } else {
            "rpm"
        };
        let text = run(
            "rpm",
            &[
                "-qa",
                "--qf",
                "%{NAME}\t%{VERSION}-%{RELEASE}\t%{SUMMARY}\n",
            ],
        )?;
        packages.extend(parse_tabbed(&text, manager, true));
    } else if which::which("dpkg-query").is_ok() {
        let manager = if which::which("apt").is_ok() {
            "apt"
        } else {
            "dpkg"
        };
        let text = run(
            "dpkg-query",
            &["-W", "-f", "${Package}\t${Version}\t${binary:Summary}\n"],
        )?;
        packages.extend(parse_tabbed(&text, manager, true));
    } else if which::which("pacman").is_ok() {
        let text = run("pacman", &["-Q"])?;
        packages.extend(text.lines().filter_map(|line| {
            let (name, version) = line.split_once(' ')?;
            Some(SystemPackage {
                name: name.to_owned().into(),
                version: Some(version.to_owned().into()),
                summary: None,
                manager: "pacman".into(),
                installed: true,
            })
        }));
    }

    if which::which("flatpak").is_ok()
        && let Ok(text) = run(
            "flatpak",
            &["list", "--app", "--columns=application,version"],
        )
    {
        packages.extend(parse_tabbed(&text, "flatpak", true));
    }

    if let Some(query) = query {
        let query = query.to_lowercase();
        packages.retain(|package| {
            package.name.to_lowercase().contains(&query)
                || package
                    .summary
                    .as_deref()
                    .is_some_and(|summary| summary.to_lowercase().contains(&query))
        });
    }
    packages.sort_by_key(|package| package.name.to_lowercase());
    packages.dedup_by(|left, right| left.manager == right.manager && left.name == right.name);
    packages.truncate(limit);
    Ok(packages)
}

fn run(program: &str, args: &[&str]) -> Result<String, Error> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| Error::Other(format!("failed to run {program}: {error}")))?;
    if !output.status.success() {
        return Err(Error::Other(format!(
            "{program} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn parse_tabbed(text: &str, manager: &str, installed: bool) -> Vec<SystemPackage> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let name = parts.next()?.trim();
            if name.is_empty() {
                return None;
            }
            let version = parts.next().map(str::trim).filter(|part| !part.is_empty());
            let summary = parts.next().map(str::trim).filter(|part| !part.is_empty());
            Some(SystemPackage {
                name: name.to_owned().into(),
                version: version.map(|v| v.to_owned().into()),
                summary: summary.map(|v| v.to_owned().into()),
                manager: manager.to_owned().into(),
                installed,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tab_separated_packages() {
        let text = "vim\t9.1-1\tThe vim editor\nbash\t5.2\tThe shell\n\n";
        let packages = parse_tabbed(text, "dnf", true);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name.as_ref(), "vim");
        assert_eq!(packages[0].version.as_deref(), Some("9.1-1"));
        assert_eq!(packages[0].summary.as_deref(), Some("The vim editor"));
    }
}
