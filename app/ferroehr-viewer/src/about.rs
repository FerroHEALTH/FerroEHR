// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What Help's About states of this build: its commit, its date and the
//! components it is built on, as `build.rs` read them.

use serde::Serialize;

// The generated source binds `ABOUT`, or refuses to compile with the reason
// the build script could not read a component.
include!(concat!(env!("OUT_DIR"), "/about.rs"));

/// This build of the viewer.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct About {
    /// The commit the build was made from, empty when the build named none.
    pub commit: &'static str,
    /// The build date as `YYYY-MM-DD`, empty when the build named none.
    pub built: &'static str,
    /// What is new in this release, one plain sentence or two each, from its
    /// lead (`RELEASE_LEAD.md`).
    pub notes: &'static [&'static str],
    /// The components the viewer is built on, with their pinned versions.
    pub components: &'static [Component],
}

/// One component and the version the build pinned.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Component {
    /// The package name.
    pub name: &'static str,
    /// The version its lockfile or manifest pins.
    pub version: &'static str,
}

impl About {
    /// What `ferroehr-viewer --version` prints: the release, then the commit
    /// and the date this build names, `unknown` for one it does not.
    #[must_use]
    pub fn version_text(&self) -> String {
        let named = |fact: &'static str| if fact.is_empty() { "unknown" } else { fact };
        format!(
            "ferroehr-viewer {}\ncommit: {}\nbuilt: {}",
            env!("CARGO_PKG_VERSION"),
            named(self.commit),
            named(self.built)
        )
    }
}

/// This build, as `build.rs` read it.
pub const BUILD: About = ABOUT;

#[cfg(test)]
mod tests {
    use super::{About, BUILD};

    #[test]
    fn the_version_text_names_the_commit_and_the_date_or_says_unknown() {
        let named = About {
            commit: "0f1e2d3",
            built: "2026-12-23",
            ..BUILD
        };
        assert_eq!(
            named.version_text(),
            concat!(
                "ferroehr-viewer ",
                env!("CARGO_PKG_VERSION"),
                "\ncommit: 0f1e2d3\nbuilt: 2026-12-23"
            )
        );
        let unnamed = About {
            commit: "",
            built: "",
            ..BUILD
        };
        assert!(
            unnamed
                .version_text()
                .ends_with("commit: unknown\nbuilt: unknown")
        );
    }

    #[test]
    fn the_build_names_the_components_it_is_built_on() {
        let names: Vec<&str> = BUILD
            .components
            .iter()
            .map(|component| component.name)
            .collect();
        assert_eq!(
            vec![
                "laravel-rust",
                "ferrohealth-session",
                "@ferrohealth/ui",
                "react"
            ],
            names,
            "About names each component the viewer is built on"
        );
        assert!(
            BUILD
                .components
                .iter()
                .all(|component| !component.version.is_empty()),
            "every component carries its pinned version"
        );
    }

    #[test]
    fn the_build_says_what_is_new_without_markdown() {
        assert!(!BUILD.notes.is_empty(), "a release names what is new in it");
        for note in BUILD.notes {
            assert!(
                !["**", "`", "](", "#"]
                    .iter()
                    .any(|mark| note.contains(mark)),
                "{note:?} is plain text"
            );
            assert!(note.len() < 300, "{note:?} fits the card");
        }
    }
}
