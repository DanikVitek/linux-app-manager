//! Read-only access to the system package managers.

use api_types::SystemPackage;
use tokio::process::Command;
use tokio::task;

use crate::error::Error;

/// Native system package manager detected on `$PATH`.
#[derive(Clone, Copy)]
enum NativeManager {
    Rpm(&'static str),
    Dpkg(&'static str),
    Pacman,
}

fn detect_managers() -> (Option<NativeManager>, bool) {
    let native = if which::which("rpm").is_ok() {
        let manager = if which::which("dnf").is_ok() {
            "dnf"
        } else if which::which("zypper").is_ok() {
            "zypper"
        } else {
            "rpm"
        };
        Some(NativeManager::Rpm(manager))
    } else if which::which("dpkg-query").is_ok() {
        let manager = if which::which("apt").is_ok() {
            "apt"
        } else {
            "dpkg"
        };
        Some(NativeManager::Dpkg(manager))
    } else if which::which("pacman").is_ok() {
        Some(NativeManager::Pacman)
    } else {
        None
    };
    let has_flatpak = which::which("flatpak").is_ok();
    (native, has_flatpak)
}

async fn query_native(native: Option<NativeManager>) -> Result<Vec<SystemPackage>, Error> {
    match native {
        Some(NativeManager::Rpm(manager)) => {
            let text = run(
                "rpm",
                &[
                    "-qa",
                    "--qf",
                    "%{NAME}\t%{VERSION}-%{RELEASE}\t%{SUMMARY}\n",
                ],
            )
            .await?;
            Ok(parse_tabbed(&text, manager, true))
        }
        Some(NativeManager::Dpkg(manager)) => {
            let text = run(
                "dpkg-query",
                &["-W", "-f", "${Package}\t${Version}\t${binary:Summary}\n"],
            )
            .await?;
            Ok(parse_tabbed(&text, manager, true))
        }
        Some(NativeManager::Pacman) => {
            let text = run("pacman", &["-Q"]).await?;
            Ok(text
                .lines()
                .filter_map(|line| {
                    let (name, version) = line.split_once(' ')?;
                    Some(SystemPackage {
                        name: name.into(),
                        version: Some(version.into()),
                        summary: None,
                        manager: "pacman".into(),
                        installed: true,
                    })
                })
                .collect())
        }
        None => Ok(Vec::new()),
    }
}

async fn query_flatpak(has_flatpak: bool) -> Vec<SystemPackage> {
    if !has_flatpak {
        return Vec::new();
    }
    match run(
        "flatpak",
        &["list", "--app", "--columns=application,version"],
    )
    .await
    {
        Ok(text) => parse_tabbed(&text, "flatpak", true),
        Err(_) => Vec::new(),
    }
}

/// List installed packages, optionally filtered by a search string.
pub async fn list_packages(
    query: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<SystemPackage>, Error> {
    let limit = limit.unwrap_or(500);
    let (native, has_flatpak) = task::spawn_blocking(detect_managers).await?;
    let (native_packages, flatpak_packages) =
        tokio::join!(query_native(native), query_flatpak(has_flatpak));
    let mut packages = native_packages?;
    packages.extend(flatpak_packages);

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

async fn run(program: &str, args: &[&str]) -> Result<String, Error> {
    let output = Command::new(program)
        .args(args)
        .output()
        .await
        .map_err(|error| Error::msg(format!("failed to run {program}: {error}")))?;
    if !output.status.success() {
        return Err(Error::msg(format!(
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
                name: name.into(),
                version: version.map(Into::into),
                summary: summary.map(Into::into),
                manager: manager.into(),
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
