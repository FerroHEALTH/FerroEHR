# `openehr-rm` — RM 1.2.0 (GENERATED) — the domain model

The Reference Model everything consumes, **generated from the vendored
BMM** by `openehr-codegen -- emit`. Spec pins are per generation: the
emitted `Generation` enum (`V1_1`/`V1_2`, `V1_2` is `#[default]`) — the enum is the ONLY pin
authority (no version constants exist in this crate);
the package version is the crate's own SemVer line
(`.claude/rules/crates-publishing.md`).

- A sibling identical across the generations (`v1_1`/`v1_2`) modulo generation
  paths is a generation-twin TEMPLATE: the hand-written source lives at
  `tools/openehr-codegen/templates/openehr-rm/…` and `emit` stamps the
  per-generation copies (`@generated-from-template` header — edit the
  template, never a stamped copy; overrides carry their adjudication).
- **NEVER hand-edit a file with a `// @generated … DO NOT EDIT` header.**
  Change the emitter (`tools/openehr-codegen/src/render/emit.rs`) and regenerate
  (`/regen-codegen`); the `codegen-drift` CI job guards this.
- **`src/draft/` is the FerroEHR-local draft packages** (`access_log`,
  `access_control`), compiled only with the `draft` feature (never a default):
  `openehr-codegen emit-drafts` generates them from
  `tools/openehr-codegen/draft/bmm/`, `emit` never touches the subtree, and
  their BMM class invariants are hand-written in `draft/invariants.rs` (the
  shared `Violation` report) and `draft/<package>/invariants.rs`, with the
  access control terminology groups in `draft/access_control/terminology.rs`. Their tests
  are `tests/it/draft/`, run with `--features draft` (CI's
  `--all-features`). If openEHR adopts a package it becomes an RM generation
  and leaves `draft`.
- Outside `draft`, hand-written invariants / spec functions live ONLY in `*_impl.rs`
  siblings, each citing its RM spec section
  (`docs/specs/openehr/RM/docs/`). Behavioural back-references
  (`PATHABLE.parent()`) use `Weak`/index, never an owning reference.
- **`src/v1_2/validate.rs` is the hand-written value-level validation layer** (the
  one non-`*_impl.rs` exception; a generation-twin TEMPLATE at
  `tools/openehr-codegen/templates/openehr-rm/validate.rs`): the
  allocation-free fast path, the shared invariant helpers, and the
  model-driven per-node checks run as their own layers beside the fast/typed
  core pair (`check_mandatory_containers`, `check_archetyped_valid`,
  `check_cluster_items_present`, `check_data_structure_shapes`; the
  `x /= Void implies not x.is_empty` family needs no evaluator — those
  attributes emit `Option<NonEmptyVec<T>>`, #1730/#2445), plus
  `validate::incomplete` — a draft as the whole document it can become
  (`completed` / `for_invariants`: a stand-in for what the class tables demand,
  and nothing an invariant would compare with one), so the one validation
  judges it too and only a violation whose `Fault` is `Wrong` refuses it (RM common
  `master06-change_control_package.adoc` §Incomplete Content). An invariant that
  fails for want of a value says so with `.missing()`; there is no second list of
  rules. The strict (`532|complete|`) path never calls it. **Container shapes carry their own bounds:**
  an optional container emits `Option<Vec<T>>` (absence and present-but-
  emptiness are distinct states the RM relies on) and a `1..*` container emits
  `openehr_base::containers::NonEmptyVec<T>` (the bound is structural, so an
  empty list is unrepresentable rather than merely rejected). Its sibling
  `validate/terminology.rs` is the openEHR terminology-group / code-set binding
  table over the `openehr-term` bundle. It and the RM-instance walk
  `validate/tree.rs` are behind the `terminology` feature (off by default,
  #7075), the ONLY path to `openehr-term`, whose bundle is CC BY-SA 3.0: a
  crate that takes only the RM or draft types carries no CC BY-SA 3.0 crate,
  and a crate that validates RM instances enables `terminology` (`openehr-its`
  `json`, `openehr-sdt` `flat`, `app/ferroehr`). Never make it a default or
  reach `openehr-term` from an ungated path (`openehr-term` reaches only
  `openehr-base`, so there is no cycle). Its sibling `validate/typed_dispatch.rs` is the AUTHORITATIVE typed
  tier: the `_type` → concrete-RM-type table that decodes a node through the
  emitted canonical-JSON `serde` impls and runs that class's `Validate` impl,
  returning `false` for a class it does not name (the caller then runs the
  GENERATED five-crate structural fallthrough, which can only be emitted
  downstream in `openehr-its`). Its table must stay in LOCKSTEP with
  `validate/fast.rs` — class membership and decode depth (`run` vs
  `run_shallow`) — a relationship the `dispatch_lockstep` gate in
  `openehr-its/tests/it/` derives from both sources. Every RM decision belongs
  here; `openehr-its` only composes the tiers, walks instances, and prefixes
  paths.
- Emission conventions are settled — do not re-litigate per class: closed
  subtype sets → untagged enums; recursion → `Box`; `_type` via the EMITTED
  manual `serde::Serialize`/`Deserialize` impls in `src/json_serde.rs` (never a
  serde DERIVE); flattened concrete structs.
- `typing.rs` and `paths/write.rs` are generation-twin TEMPLATES
  (`tools/openehr-codegen/templates/openehr-rm/`): `typing` parses and prints
  generic RM type names (`RmType`) and types an attribute or an `RmPath` below
  an instantiated class over the static model, substituting the formal
  parameter each `RmAttribute`/`RmTypeRef` keeps in `formal`; `paths::write`
  is `item_at_path_mut` and `set_at_path`, the writes the RM does not define
  (our own design, documented in the module).
- The BMM-generated RM *model* (attribute→types, multiplicity,
  descendants, and the computed attributes the BMM's no-argument functions
  declare, kept apart from the stored ones) feeds the AQL planner and the
  validator — treat model-shape
  changes as engine-facing and re-run the CNF pipeline.
- Downstream crates consume these types directly; never add
  application-specific helpers here.
- `src/release.rs` is hand-written at the crate root (auto-declared in
  `lib.rs`): `Generation::earliest_for_composition`, the oldest generation
  whose canonical-JSON decode accepts a COMPOSITION (for
  `ARCHETYPED.rm_version`). A new generation extends its exhaustive
  `successor` and `decode_composition` matches.

- `src/json_serde.rs` is GENERATED by `emit-json` — the canonical-JSON
  `serde::Serialize`/`Deserialize` impls for this crate's types, over the shared
  hand-written runtime `openehr_base::serde_support`. Never hand-edit it; change
  `tools/openehr-codegen/src/render/emit_json.rs` and regenerate.
