// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Reads a vendored PROC or CDS file with the component's spec-text patches
//! applied, so the class-table test checks the authored BMMs against the
//! corrected text. The patches are the zero-context `<issue>-<slug>.patch`
//! files under `docs/specs/openehr/<C>/patches/`, which
//! `scripts/checks/spec-patches.sh` also applies; the vendored file is never
//! written.
//!
//! No openEHR spec governs this: our own design (#7386).

use std::path::{Path, PathBuf};

/// The component directory `path` lies in: the nearest ancestor holding the
/// upstream `manifest.json`.
fn component_root(path: &Path) -> &Path {
    path.ancestors()
        .find(|a| a.join("manifest.json").is_file())
        .expect("a vendored file lies in a component with a manifest")
}

/// The component's patches, in the order of the issue number each file name
/// starts with.
fn patches(root: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(root.join("patches")) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = dir
        .map(|e| e.expect("the patch directory lists").path())
        .filter(|p| p.extension().is_some_and(|e| e == "patch"))
        .collect();
    out.sort_by_key(|p| {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let issue: u32 = name
            .split_once('-')
            .and_then(|(n, _)| n.parse().ok())
            .expect("a patch is named <issue>-<slug>.patch");
        (issue, name)
    });
    out
}

/// One hunk: the 0-based index of the first line it replaces in the file as
/// the patch found it, the lines it removes and the lines it adds.
struct Hunk {
    start: usize,
    removed: Vec<String>,
    added: Vec<String>,
}

/// The hunks of `patch` that touch `rel`, the file's path in the component.
fn hunks(patch: &str, rel: &str) -> Vec<Hunk> {
    let mut out = Vec::new();
    let mut on_file = false;
    for line in patch.lines() {
        if line.starts_with("--- ") {
            on_file = false;
        } else if let Some(path) = line.strip_prefix("+++ ") {
            on_file = path.strip_prefix("b/") == Some(rel);
        } else if let Some(range) = line.strip_prefix("@@ -") {
            if on_file {
                let old = range
                    .split_once(' ')
                    .expect("a hunk header has two ranges")
                    .0;
                let (first, count) = old.split_once(',').unwrap_or((old, "1"));
                let first: usize = first.parse().expect("a hunk starts at a line number");
                // NOTE: GNU diffutils "Detailed Unified": an empty old range names the line the hunk follows.
                let start = if count == "0" {
                    first
                } else {
                    first
                        .checked_sub(1)
                        .expect("a hunk starts at line 1 or later")
                };
                out.push(Hunk {
                    start,
                    removed: Vec::new(),
                    added: Vec::new(),
                });
            }
        } else if on_file && let Some(h) = out.last_mut() {
            if let Some(l) = line.strip_prefix('-') {
                h.removed.push(l.to_owned());
            } else if let Some(l) = line.strip_prefix('+') {
                h.added.push(l.to_owned());
            }
        }
    }
    out
}

/// The text of `path` with every patch of its component applied; a file a
/// patch creates starts empty.
pub(super) fn read(path: &Path) -> String {
    let root = component_root(path);
    let rel = path
        .strip_prefix(root)
        .expect("the file lies under its component")
        .to_string_lossy()
        .replace('\\', "/");
    let created = |body: &str| {
        body.lines()
            .zip(body.lines().skip(1))
            .any(|(old, new)| old == "--- /dev/null" && new.strip_prefix("+++ b/") == Some(&rel))
    };
    let bodies: Vec<(PathBuf, String)> = patches(root)
        .into_iter()
        .map(|p| {
            let body = std::fs::read_to_string(&p).expect("the patch reads");
            (p, body)
        })
        .collect();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) if bodies.iter().any(|(_, b)| created(b)) => String::new(),
        Err(e) => panic!("{}: the vendored file reads: {e}", path.display()),
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for (patch, body) in &bodies {
        let mut offset: isize = 0;
        for h in hunks(body, &rel) {
            let at = h
                .start
                .checked_add_signed(offset)
                .expect("the hunk lies in the file");
            let end = at + h.removed.len();
            assert!(
                lines.get(at..end) == Some(h.removed.as_slice()),
                "{}: no longer applies to {rel}: drop or rebase this patch",
                patch.display()
            );
            lines.splice(at..end, h.added.iter().cloned());
            offset += h.added.len().cast_signed() - h.removed.len().cast_signed();
        }
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') || text.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{hunks, read};
    use std::path::Path;

    fn proc_file(rel: &str) -> String {
        read(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../docs/specs/openehr/PROC")
                .join(rel),
        )
    }

    #[test]
    fn the_patched_table_names_receiver() {
        let t = proc_file("docs/UML/classes/task_notification_record.adoc");
        assert!(t.contains("|*receiver*:"));
        assert!(!t.contains("reciever"));
    }

    #[test]
    fn a_file_no_patch_touches_reads_unchanged() {
        let rel = "docs/UML/classes/task_plan.adoc";
        let raw = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../docs/specs/openehr/PROC")
                .join(rel),
        )
        .expect("reads");
        assert_eq!(proc_file(rel), raw);
    }

    #[test]
    fn hunks_are_taken_only_for_the_named_file() {
        let p = "--- a/a.adoc\n+++ b/a.adoc\n@@ -2 +2 @@\n-x\n+y\n--- a/b.adoc\n+++ b/b.adoc\n@@ -1 +1 @@\n-p\n+q\n";
        let h = hunks(p, "b.adoc");
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].start, 0);
        assert_eq!(h[0].removed, ["p"]);
        assert_eq!(h[0].added, ["q"]);
    }

    #[test]
    fn an_insertion_follows_the_line_its_empty_range_names() {
        let p = "--- a/a.adoc\n+++ b/a.adoc\n@@ -2,0 +3,1 @@\n+new\n--- /dev/null\n+++ b/c.adoc\n@@ -0,0 +1,1 @@\n+first\n";
        let h = hunks(p, "a.adoc");
        assert_eq!(
            (h[0].start, h[0].removed.len(), h[0].added.len()),
            (2, 0, 1)
        );
        let c = hunks(p, "c.adoc");
        assert_eq!(c[0].start, 0);
        assert_eq!(c[0].added, ["first"]);
    }
}
