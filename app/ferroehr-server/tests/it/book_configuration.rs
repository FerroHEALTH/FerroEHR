// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The book's configuration blocks for a first administrator, read by the
//! built `ferroehr config check`, so a page never shows a configuration the
//! server refuses. No openEHR spec governs configuration: our own design.

#![expect(
    clippy::expect_used,
    reason = "clippy's in-test lint scoping (clippy.toml `allow-*-in-tests`) only reaches \
              `#[test]`-annotated functions, so it misses this module's fixture helpers; a \
              failing fixture must panic at the fixture (the Rust Book ch11)"
)]

use crate::wiring::config_check;

/// The password hash a page shows, its salt and hash left out.
const SHOWN: &str = "$argon2id$v=19$m=19456,t=2,p=1$…$…";

/// An Argon2id PHC string of the same parameters.
const HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaGhhc2hoYQ";

/// The one TOML block that sets `first_admin` on the book page at `page`, a
/// path from this crate, with [`HASH`] for the hash the page leaves out.
fn first_admin_block(page: &str) -> String {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(page);
    let text = std::fs::read_to_string(path).expect("the book page is readable");
    let mut blocks = text
        .split("\n```toml\n")
        .skip(1)
        .filter_map(|rest| rest.split_once("\n```").map(|(block, _)| block))
        .filter(|block| block.contains("\nfirst_admin = "));
    let block = blocks
        .next()
        .expect("the page shows a block with first_admin");
    assert_eq!(
        blocks.next(),
        None,
        "{page} shows a second block with first_admin"
    );
    assert!(block.contains(SHOWN), "{page} shows {SHOWN}: {block}");
    block.replace(SHOWN, HASH)
}

/// The first administrator with no party table passes, with the warning that
/// says how to end it.
#[test]
fn the_first_grant_s_block_passes_with_a_warning() {
    let (ok, text) = config_check(&first_admin_block(
        "../../website/book/src/operational-policy.md",
    ));
    assert!(ok, "{text}");
    assert!(
        text.contains("warning: the first administrator \"first-admin\" signs in without a PERSON"),
        "{text}"
    );
}

/// The administrator beside a party table is mapped, so nothing is warned of.
#[test]
fn the_auth_section_s_block_passes_without_a_warning() {
    let (ok, text) = config_check(&first_admin_block(
        "../../website/book/src/installation/config-auth.md",
    ));
    assert!(ok, "{text}");
    assert!(!text.contains("warning:"), "{text}");
}

/// What refuses the start for its configuration alone refuses the check before an
/// upgrade, so nobody finds it after the migrations (our own design, #8361).
#[test]
fn a_production_profile_with_an_open_gap_does_not_pass_the_check() {
    let (ok, text) = config_check(
        "[deployment]\nprofile = \"production\"\n\n[database]\nurl = \"postgres://h1:5432/p1\"\n\n\
         [api]\nsystem_id = \"cdr.example\"\n\n[record]\nsubject_index = \"local\"\n\n[auth]\nenabled = false\n",
    );
    assert!(!ok, "{text}");
    assert!(text.contains("withdrawals_not_kept"), "{text}");
    assert!(!text.contains("configuration OK"), "{text}");
}
