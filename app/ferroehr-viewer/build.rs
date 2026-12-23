// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1
//! Emits what Help's About states of this build (`src/about.rs`): its commit,
//! its date, what is new in its release and the versions of the components it
//! is built on, read from the repository's committed files.
//!
//! A component this script cannot find, or a release lead written for another
//! version, stops the build: the generated source carries a `compile_error!`
//! naming what went wrong, so Help never states what has no source.

use std::fs;
use std::path::{Path, PathBuf};

/// Reads the build's facts and writes the constant `src/about.rs` includes.
#[expect(
    clippy::disallowed_methods,
    reason = "a build script reads what Cargo sets in its environment"
)]
fn main() {
    let Some(out_dir) = std::env::var_os("OUT_DIR") else {
        println!("cargo::warning=OUT_DIR is unset, so About cannot be written");
        return;
    };
    let about = match workspace_root().and_then(|root| about(&root)) {
        Ok(about) => about,
        Err(reason) => format!(
            "compile_error!({reason:?});\n\
             /// The build this script could not read.\n\
             const ABOUT: About = About {{ commit: \"\", built: \"\", notes: &[], components: &[] }};\n"
        ),
    };
    let path = Path::new(&out_dir).join("about.rs");
    if let Err(error) = fs::write(&path, about) {
        println!("cargo::warning=cannot write {}: {error}", path.display());
    }
}

/// The components Help's About names, each with the file that pins it.
const COMPONENTS: [(&str, &str); 4] = [
    ("laravel-rust", "Cargo.lock"),
    ("ferrohealth-session", "Cargo.lock"),
    ("@ferrohealth/ui", "app/ferroehr-viewer/package.json"),
    ("react", "app/ferroehr-viewer/package.json"),
];
/// What Help's About states of this build: the commit, the build date and
/// the versions of the components the viewer is built on.
///
/// The commit is `FERROEHR_GIT_SHA`, else the `GITHUB_SHA` of the release
/// runner, and the build date is `SOURCE_DATE_EPOCH` (the reproducible-builds
/// convention, <https://reproducible-builds.org/specs/source-date-epoch/>).
/// A build that names neither states none; a component this script cannot
/// find stops the build.
#[expect(
    clippy::disallowed_methods,
    reason = "a build script reads what Cargo sets in its environment"
)]
fn about(root: &Path) -> Result<String, String> {
    for name in ["FERROEHR_GIT_SHA", "GITHUB_SHA", "SOURCE_DATE_EPOCH"] {
        println!("cargo::rerun-if-env-changed={name}");
    }
    let commit = std::env::var("FERROEHR_GIT_SHA")
        .or_else(|_unset| std::env::var("GITHUB_SHA"))
        .unwrap_or_default();
    let built = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(epoch) => date_of(epoch.trim())?,
        Err(_unset) => String::new(),
    };
    let release = std::env::var("CARGO_PKG_VERSION")
        .map_err(|error| format!("cargo sets CARGO_PKG_VERSION: {error}"))?;
    let notes = news(&read(root, "RELEASE_LEAD.md")?, &release)?;
    let mut components = String::new();
    for (name, file) in COMPONENTS {
        let version = if file.ends_with("Cargo.lock") {
            locked(&read(root, file)?, name)
        } else {
            pinned(&read(root, file)?, name)
        }
        .ok_or_else(|| format!("{file} pins no version of {name}"))?;
        line(
            &mut components,
            &format!("        Component {{ name: {name:?}, version: {version:?} }},"),
        );
    }
    Ok(format!(
        "/// What this build read of its commit, its date and its components.\n\
         const ABOUT: About = About {{\n\
         \x20   commit: {:?},\n\
         \x20   built: {built:?},\n\
         \x20   notes: &{notes:?},\n\
         \x20   components: &[\n{components}    ],\n\
         }};\n",
        commit.trim()
    ))
}

/// What is new in `release`: the items of the first list of its lead, as plain
/// text. The release PR writes the lead (docs/release.md).
fn news(lead: &str, release: &str) -> Result<Vec<String>, String> {
    let mut lines = lead.lines();
    let heading = lines.next().unwrap_or_default();
    if heading != format!("# {release}") {
        return Err(format!(
            "RELEASE_LEAD.md opens with {heading:?} and this is release {release}: \
             the release PR writes the lead of its release (docs/release.md)."
        ));
    }
    let mut items: Vec<String> = Vec::new();
    for line in lines {
        if let Some(item) = line.strip_prefix("- ") {
            items.push(item.trim().to_owned());
        } else if let (Some(item), true) = (items.last_mut(), line.starts_with("  ")) {
            item.push(' ');
            item.push_str(line.trim());
        } else if !items.is_empty() && !line.trim().is_empty() {
            break;
        }
    }
    if items.is_empty() {
        return Err(format!(
            "RELEASE_LEAD.md lists nothing that is new in {release}."
        ));
    }
    Ok(items.iter().map(|item| plain(item)).collect())
}

/// `item` without its Markdown marks and issue numbers: a link keeps its text.
fn plain(item: &str) -> String {
    let mut out = String::new();
    let mut rest = item;
    while let Some((before, group)) = rest.split_once('(') {
        let Some((inside, after)) = group.split_once(')') else {
            break;
        };
        rest = after;
        if let Some((head, text)) = before.strip_suffix(']').and_then(|b| b.rsplit_once('[')) {
            out.push_str(head);
            out.push_str(text);
            continue;
        }
        let kept: Vec<&str> = inside
            .split(", ")
            .filter(|part| !part.starts_with('#'))
            .collect();
        if kept.is_empty() {
            out.push_str(before.trim_end());
        } else {
            out.push_str(before);
            out.push('(');
            out.push_str(&kept.join(", "));
            out.push(')');
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

/// The version `Cargo.lock` records for the package `name`.
fn locked(lock: &str, name: &str) -> Option<String> {
    let entry = format!("name = \"{name}\"\nversion = \"");
    let rest = lock.split(&entry).nth(1)?;
    rest.split('"').next().map(str::to_owned)
}

/// The version `package.json` pins for the dependency `name`.
#[expect(
    clippy::disallowed_types,
    reason = "the build script reads the committed package manifest by path"
)]
fn pinned(manifest: &str, name: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    ["dependencies", "devDependencies"]
        .iter()
        .find_map(|table| manifest.get(table)?.get(name)?.as_str())
        .map(str::to_owned)
}

/// The UTC date, as `YYYY-MM-DD`, of a count of seconds since the epoch.
///
/// The civil date of a day count follows Howard Hinnant's `civil_from_days`
/// (<https://howardhinnant.github.io/date_algorithms.html#civil_from_days>).
#[expect(
    clippy::integer_division,
    reason = "the civil calendar counts whole days, months and years"
)]
fn date_of(epoch: &str) -> Result<String, String> {
    let seconds: i64 = epoch
        .parse()
        .map_err(|error| format!("SOURCE_DATE_EPOCH is no count of seconds: {error}"))?;
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Ok(format!("{year:04}-{month:02}-{day:02}"))
}

/// The workspace root, two levels above this crate.
#[expect(
    clippy::disallowed_methods,
    reason = "a build script reads what Cargo sets in its environment"
)]
fn workspace_root() -> Result<PathBuf, String> {
    let manifest = std::env::var("CARGO_MANIFEST_DIR")
        .map_err(|error| format!("cargo sets CARGO_MANIFEST_DIR: {error}"))?;
    Path::new(&manifest)
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("{manifest} does not sit two levels below the workspace root"))
}

/// Reads a committed file, and watches it for the next build.
fn read(root: &Path, relative: &str) -> Result<String, String> {
    let path = root.join(relative);
    println!("cargo:rerun-if-changed={}", path.display());
    fs::read_to_string(&path).map_err(|error| {
        format!(
            "About states facts from {relative}, which did not read: {error}. \
             The build stops rather than stating a version with no source."
        )
    })
}

/// Appends one line to the constant being written.
fn line(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}
