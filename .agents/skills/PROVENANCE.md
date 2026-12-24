<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Laravel for Rust's Agent Skills

- **Source:** `.agents/skills/` and `LICENSE.md` of the starter kit
  <https://github.com/laravel/rust> at tag `v0.5.0`, commit
  `2b825621c61a6118256dcc3186a084f18ef2da4b`, the skills a new application of laravel-rust 0.5.0
  ships. Copied verbatim by `scripts/vendor/laravel-skills.sh`.
- **Licence:** MIT, Copyright (c) Laravel Holdings Inc., in `LICENSE.md`
  beside the skills.
- **Pin:** the row "Laravel for Rust" of FerroUI's `docs/VERSIONS.md`.
  The `guards` job runs `scripts/vendor/laravel-skills.sh --check`,
  which fails when a file differs from the pinned commit's or this file
  records another pin.
- **Refresh:** move the row to the new release and its tag's commit, run
  `scripts/vendor/laravel-skills.sh`, read the diff of every skill, and
  release FerroUI so each console copies the new skills with its
  `laravel-rust` bump.
- **Never edited.** A disagreement with the bundled framework docs is an
  `upstream-report` issue; family guidance goes in `agent-kit/skills/`.
