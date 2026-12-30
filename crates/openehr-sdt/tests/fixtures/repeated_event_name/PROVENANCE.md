# `repeated_event_name.en.v1`: a repo-authored regression fixture

Derived from `../named_event/named_event.opt`, which is itself derived from the
openEHR CNF Robot fixture
`docs/specs/openehr/CNF/tests/platform/robot/_resources/test_data_sets/valid_templates/minimal_persistent/persistent_minimal.opt`
(specifications-CNF, commit `33251d2abe5a75c042e11c9385d2e9a79aa15904`,
CC-BY-SA 3.0 Unported), and licensed under the same terms as a derivative
work. `LICENSE-CC-BY-SA-3.0` at the repository root is the licence text; the
declaration is in `REUSE.toml`.

## What was changed and why

The carrier issue is #8677: a template may constrain two events under one node
id and tell them apart by name, one of them at most once and the other any
number of times. The first folds out of the Web Template and the second stays a
node of it (`master04 §Conditionally Collapsed Wrapper Types`). No template in
a vendored corpus has that shape. The edits to `named_event.opt`:

- the `POINT_EVENT[at0002]` stands twice, named `Baseline` with occurrences
  `0..1` and named `Follow up` with occurrences `0..*`;
- the identifiers and term definitions are renamed to describe the fixture.

Everything else is `named_event.opt` unchanged.
