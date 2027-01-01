// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every reader judges a version by what its own content states: an earlier version
//! of an object that is deleted, and one of another template than the latest. A
//! logical delete leaves the head without content (RM common master06 §Logical
//! Deletion); the rules are the draft access control's.

use ferroehr::access_eval::condition::query::OptOuts;
use ferroehr::aql::sql::composition_reads::CompositionReads;
use ferroehr::service::ehr::scope::Unscoped;

use super::imported_template::{ABSENT, import, on_template};
use super::*;
use crate::access_eval_steps::{CATEGORIES, categories};
use crate::outbox_access::{Reader, commit_settings, contribution_of, granted_feed};

/// Every version that holds a composition.
const VERSIONS: &str = "SELECT c/uid/value FROM EHR e \
     CONTAINS VERSION v[all_versions] CONTAINS COMPOSITION c";
/// The commit time of the latest version of each composition, a deletion too.
const COMMITS: &str = "SELECT v/uid/value FROM EHR e CONTAINS VERSION v[latest_version]";
/// The root archetype of the compositions of these tests.
const ENCOUNTER: &str = "openEHR-EHR-COMPOSITION.encounter.v1";
/// The template the test category map places in mental health.
const PSYCH: &str = "psych_note.v1";

/// Deletes the composition `id` of EHR `index`, whose latest version is the first.
async fn delete(world: &World, index: usize, id: &str) {
    let uid = format!("{id}::{DEFAULT_SYSTEM_ID}::1");
    world
        .svc
        .delete_composition(
            world.ehrs[index].0,
            &uid.parse().expect("a version uid"),
            crate::fixtures::deleting(None),
            &Unscoped,
        )
        .await
        .expect("the delete");
}

/// The evaluator of a professional of `world`, over the test category map.
fn mapped(world: &World) -> Arc<RequestAccess> {
    launched(world, None)
}

/// [`mapped`], the request narrowed to the hospital's `episode` when it names one.
fn launched(world: &World, episode: Option<&str>) -> Arc<RequestAccess> {
    let ask = Ask::professional(world);
    let episode =
        episode.map(|id| Arc::from([ferroehr::versioning::episode::EpisodeKey::of(HOSPITAL, id)]));
    Arc::new(RequestAccess::new(
        ask.caller,
        Asking {
            operation: OperationClass::Query,
            purpose: None,
            reason: None,
            opt_out_override: false,
            episodes: episode,
        },
        InForce {
            policy: None,
            categories: categories(),
            server_default: AccessDefault::Open,
            now: jiff::Timestamp::now(),
            grants: None,
        },
    ))
}

/// [`mapped`], having judged EHR `index`, as the gate judges it before a read of it.
async fn judged(world: &World, index: usize) -> Arc<RequestAccess> {
    judged_by(world, index, mapped(world)).await
}

/// `access`, having judged EHR `index`.
async fn judged_by(world: &World, index: usize, access: Arc<RequestAccess>) -> Arc<RequestAccess> {
    let verdict = world.svc.ehr_verdict(&access, world.ehrs[index].0);
    verdict.await.expect("the EHR is judged");
    access
}

/// Whether `aql` serves a version of the composition `id` to a professional.
async fn queried(world: &World, aql: &str, id: &str) -> bool {
    queried_by(world, mapped(world), aql, id).await
}

/// Whether `aql` serves a version of the composition `id` to `access`.
async fn queried_by(world: &World, access: Arc<RequestAccess>, aql: &str, id: &str) -> bool {
    let classes = world.svc.ehr_access_classes().await.expect("the classes");
    let condition = Box::pin(with_request_access(Arc::clone(&access), async {
        access.condition(&classes, Care::Census(Vec::new().into()), OptOuts::Lifted)
    }))
    .await;
    let read = served_under(world, &access, condition, aql).await;
    read.iter().any(|read| read == id)
}

/// Whether the export of EHR `index` for a professional names the composition `id`.
async fn exported(world: &World, index: usize, id: &str) -> bool {
    let run = world.svc.export_ehr(world.ehrs[index].0, &Unscoped);
    let extract = Box::pin(with_request_access(judged(world, index).await, run))
        .await
        .expect("the export");
    extract.to_string().contains(id)
}

/// Whether a professional reads the CONTRIBUTION that committed the first version
/// of the composition `id` of EHR `index`.
async fn contributed(world: &World, index: usize, id: &str) -> bool {
    let contribution: uuid::Uuid = sqlx::query_scalar(
        "SELECT contribution_id FROM clinical.version \
         WHERE vo_id = $1::uuid AND sys_version = 1",
    )
    .bind(id)
    .fetch_one(&world.db.pool())
    .await
    .expect("the contribution");
    let run = world
        .svc
        .ehr_contribution(world.ehrs[index].0, contribution, false);
    match Box::pin(with_request_access(judged(world, index).await, run)).await {
        Ok(read) => read.body.to_string().contains(id),
        Err(ferroehr::error::ServiceError::NotFound(_)) => false,
        Err(error) => panic!("the contribution is judged: {error}"),
    }
}

/// Whether `access` reads version `version` of the composition `id` of EHR `index` by
/// its name, a logical delete too.
async fn named_read(
    world: &World,
    index: usize,
    access: Arc<RequestAccess>,
    (id, version): (&str, u32),
) -> bool {
    let uid = format!("{id}::{DEFAULT_SYSTEM_ID}::{version}")
        .parse()
        .expect("a version uid");
    let run = world
        .svc
        .composition_version_envelope(world.ehrs[index].0, uid);
    match Box::pin(with_request_access(
        judged_by(world, index, access).await,
        run,
    ))
    .await
    {
        Ok(_) => true,
        Err(ferroehr::error::ServiceError::NotFound(_)) => false,
        Err(error) => panic!("the version is judged: {error}"),
    }
}

/// The tag keys a professional reads in EHR `index`.
async fn tag_keys(world: &World, index: usize) -> Vec<String> {
    let run = world
        .svc
        .ehr_tags_get(world.ehrs[index].0, None, None, None);
    let tags = Box::pin(with_request_access(judged(world, index).await, run))
        .await
        .expect("the tags");
    tags.iter().map(|tag| tag.key().to_owned()).collect()
}

/// Settings that refuse what `data` names.
fn refusing(data: &Value) -> Value {
    settings(
        "open",
        &[directive("restriction", "deny", &json!({ "data": [data] }))],
        &[],
    )
}

/// Every version, the export and the contribution leave a composition out that a
/// restriction names by template, by archetype or by category, before its deletion
/// and after it.
#[tokio::test]
async fn a_deleted_composition_stays_under_the_rule_that_names_it() {
    let scopes = [
        json!({ "templates": [PSYCH] }),
        json!({ "archetypes": [{ "_type": "ARCHETYPE_ID", "value": ENCOUNTER }] }),
        json!({ "categories": [coded(CATEGORIES, "mental-health")] }),
    ];
    for scope in scopes {
        let mut world = Box::pin(World::new()).await;
        let (index, id) = import(&mut world, PSYCH).await;
        assert!(queried(&world, VERSIONS, &id).await, "no rule, no refusal");
        assert!(exported(&world, index, &id).await);
        world.settings(index, &refusing(&scope)).await;
        for deleted in [false, true] {
            if deleted {
                delete(&world, index, &id).await;
            }
            let case = format!("{scope}, deleted: {deleted}");
            assert!(!queried(&world, VERSIONS, &id).await, "versions: {case}");
            assert!(!queried(&world, COMMITS, &id).await, "commits: {case}");
            assert!(!exported(&world, index, &id).await, "export: {case}");
            assert!(
                !contributed(&world, index, &id).await,
                "contribution: {case}"
            );
        }
    }
}

/// A deleted composition no rule names stays readable by its versions, so the
/// judgement refuses no more than the rule does.
#[tokio::test]
async fn a_rule_on_another_template_leaves_a_deleted_composition() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    let other = on_template("open", "restriction", "deny", "Invented.Other.v1");
    world.settings(index, &other).await;
    delete(&world, index, &id).await;
    assert!(queried(&world, VERSIONS, &id).await);
    assert!(queried(&world, COMMITS, &id).await);
    assert!(exported(&world, index, &id).await);
    assert!(contributed(&world, index, &id).await);
}

/// Containments whose first column names a version of the composition `id`: a
/// `VERSION` under `OR`, one that holds what `OR` and `AND` join, and predicates on
/// the template and the uid its row holds (QUERY master03 §Containment).
fn version_forms(id: &str) -> [String; 9] {
    let first = format!("VERSION v[uid/value = '{id}::{DEFAULT_SYSTEM_ID}::1']");
    let every = "VERSION v[all_versions]";
    let of = format!("COMPOSITION c[archetype_details/template_id/value = '{PSYCH}']");
    [
        format!(
            "SELECT c/uid/value FROM EHR e CONTAINS (({every} CONTAINS COMPOSITION c) OR FOLDER f)"
        ),
        "SELECT v/uid/value FROM EHR e CONTAINS (VERSION v OR FOLDER f)".to_owned(),
        format!("SELECT v/uid/value FROM EHR e CONTAINS ({every} OR FOLDER f)"),
        format!(
            "SELECT c/uid/value FROM EHR e CONTAINS {every} CONTAINS (COMPOSITION c OR FOLDER f)"
        ),
        format!(
            "SELECT c/uid/value FROM EHR e CONTAINS {every} CONTAINS (COMPOSITION c AND COMPOSITION d)"
        ),
        format!("SELECT c/uid/value FROM EHR e CONTAINS {every} CONTAINS {of}"),
        format!("SELECT c/uid/value FROM EHR e CONTAINS (({every} CONTAINS {of}) OR FOLDER f)"),
        format!("SELECT v/uid/value FROM EHR e CONTAINS {first}"),
        format!("SELECT v/uid/value FROM EHR e CONTAINS ({first} OR FOLDER f)"),
    ]
}

/// The EHRs that hold no version of a composition.
const WITHOUT: &str = "SELECT e/ehr_id/value FROM EHR e \
     NOT CONTAINS VERSION v[all_versions] CONTAINS COMPOSITION c";

/// No form of a `VERSION` tells of a composition a restriction names by template,
/// before its deletion and after it, and `NOT CONTAINS` keeps its EHR as one that
/// holds none.
#[tokio::test]
async fn no_version_form_tells_of_a_version_a_rule_names() {
    for refused in [false, true] {
        let mut world = Box::pin(World::new()).await;
        let (index, id) = import(&mut world, PSYCH).await;
        let ehr = world.ehrs[index].0.to_string();
        if refused {
            let covering = refusing(&json!({ "templates": [PSYCH] }));
            world.settings(index, &covering).await;
        }
        for deleted in [false, true] {
            if deleted {
                delete(&world, index, &id).await;
            }
            for form in version_forms(&id) {
                assert_eq!(
                    queried(&world, &form, &id).await,
                    !refused,
                    "refused: {refused}, deleted: {deleted}, {form}"
                );
            }
            assert_eq!(
                queried(&world, WITHOUT, &ehr).await,
                refused,
                "NOT CONTAINS, refused: {refused}, deleted: {deleted}"
            );
        }
    }
}

/// Versions of one content share their node rows and may differ in their origin: the
/// one a rule names is withheld from an `OR` below a `FOLDER`, and the other is
/// served.
#[tokio::test]
async fn an_or_branch_judges_each_version_of_one_content() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let same = composition("one content");
    let vo = world
        .svc
        .create_composition(ehr, uv(&same, "249", None))
        .await
        .expect("the composition")
        .vo_id;
    let id = vo.0.to_string();
    let [first, second] = [1, 2].map(|n| format!("{id}::{DEFAULT_SYSTEM_ID}::{n}"));
    world
        .svc
        .update_composition(ehr, vo, uv(&same, "251", Some(&first)))
        .await
        .expect("the update");
    let mut tree = crate::fixtures::folder("record");
    tree["items"] = json!([object_ref(&id)]);
    world
        .svc
        .create_directory(ehr, uv(&tree, "249", None))
        .await
        .expect("the directory");
    sqlx::query(
        "UPDATE clinical.version SET origins = '[\"elsewhere.example\"]' \
         WHERE vo_id = $1::uuid AND sys_version = 1",
    )
    .bind(&id)
    .execute(&world.db.pool())
    .await
    .expect("the first version is of another system");
    let of = |uid: &str| {
        format!(
            "SELECT c/uid/value FROM EHR e CONTAINS FOLDER f CONTAINS \
             ((VERSION v[all_versions] CONTAINS COMPOSITION c) OR FOLDER g) \
             WHERE c/uid/value = '{uid}'"
        )
    };
    for uid in [&first, &second] {
        assert!(queried(&world, &of(uid), &id).await, "no rule: {uid}");
    }
    let covering = refusing(&json!({ "origins": ["elsewhere.example"] }));
    world.settings(0, &covering).await;
    assert!(!queried(&world, &of(&first), &id).await, "the one it names");
    assert!(queried(&world, &of(&second), &id).await, "the other");
}

/// Below a `VERSION` over a `FOLDER`, a folder nested in it is judged as the version
/// it is content of, and a composition it refers to as the latest version, the one
/// read there (QUERY master03 §Version predicate), whatever an earlier one states.
#[tokio::test]
async fn what_a_folder_holds_below_a_version_is_judged_by_the_version_read() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let same = composition("filed");
    let vo = world
        .svc
        .create_composition(ehr, uv(&same, "249", None))
        .await
        .expect("the composition")
        .vo_id;
    let filed = vo.0.to_string();
    let first_filed = format!("{filed}::{DEFAULT_SYSTEM_ID}::1");
    world
        .svc
        .update_composition(ehr, vo, uv(&same, "251", Some(&first_filed)))
        .await
        .expect("the update");
    let mut tree = crate::fixtures::folder("record");
    tree["items"] = json!([object_ref(&filed)]);
    tree["folders"] = json!([crate::fixtures::folder("nested")]);
    let first = Box::pin(world.svc.create_directory(ehr, uv(&tree, "249", None)))
        .await
        .expect("the directory")
        .uid;
    let second = Box::pin(
        world
            .svc
            .update_directory(ehr, uv(&tree, "251", Some(&first))),
    )
    .await
    .expect("the directory's second version")
    .uid;
    let directory = first.split("::").next().expect("an object id").to_owned();
    for id in [&filed, &directory] {
        sqlx::query(
            "UPDATE clinical.version SET origins = '[\"elsewhere.example\"]' \
             WHERE vo_id = $1::uuid AND sys_version = 1",
        )
        .bind(id)
        .execute(&world.db.pool())
        .await
        .expect("the first version is of another system");
    }
    let from = "FROM EHR e CONTAINS VERSION v[all_versions] CONTAINS FOLDER f CONTAINS";
    let nested = |uid: &str| {
        [
            "FOLDER g",
            "(FOLDER g OR COMPOSITION d[name/value = 'none'])",
        ]
        .map(|below| format!("SELECT g/uid/value {from} {below} WHERE g/uid/value = '{uid}'"))
    };
    let referred = ["COMPOSITION c", "(COMPOSITION c OR FOLDER g)"]
        .map(|below| format!("SELECT c/uid/value {from} {below}"));
    for uid in [&first, &second] {
        for aql in nested(uid) {
            assert!(queried(&world, &aql, &directory).await, "no rule: {aql}");
        }
    }
    let covering = refusing(&json!({ "origins": ["elsewhere.example"] }));
    world.settings(0, &covering).await;
    for aql in nested(&first) {
        assert!(!queried(&world, &aql, &directory).await, "named: {aql}");
    }
    for aql in nested(&second) {
        assert!(queried(&world, &aql, &directory).await, "the other: {aql}");
    }
    for aql in &referred {
        assert!(queried(&world, aql, &filed).await, "the latest: {aql}");
    }
    sqlx::query(
        "UPDATE clinical.version SET origins = '[\"elsewhere.example\"]' WHERE vo_id = $1::uuid",
    )
    .bind(&filed)
    .execute(&world.db.pool())
    .await
    .expect("the latest version is of another system too");
    for aql in &referred {
        assert!(!queried(&world, aql, &filed).await, "the latest: {aql}");
    }
}

/// A draft that states no template yet (RM common master06 §Incomplete Content) is
/// judged by the last one stated before it, as the version before it is.
#[tokio::test]
async fn a_draft_without_a_template_is_judged_by_the_last_one_stated() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let id = world.ehrs[0].2[0].clone();
    let [first, second] = [1, 2].map(|n| format!("{id}::{DEFAULT_SYSTEM_ID}::{n}"));
    states_template(&world, &id, 1, ABSENT).await;
    let mut draft: ferroehr::service::version_update::WriteRequest<Value> =
        uv(&composition("to be finished"), "251", Some(&first));
    draft.lifecycle_state = Some("553".to_owned());
    let draft = draft.map(ferroehr::service::content::Content::Lacking);
    let vo = VoId(id.parse().expect("a composition id"));
    world
        .svc
        .update_composition_content(ehr, vo, draft)
        .await
        .expect("the draft");
    let template = world.svc.template_of_version(vo, None).await;
    assert_eq!(template.expect("the template").as_deref(), Some(ABSENT));
    for refused in [false, true] {
        if refused {
            let covering = on_template("open", "restriction", "deny", ABSENT);
            world.settings(0, &covering).await;
        }
        for uid in [&first, &second] {
            let aql = format!("{VERSIONS} WHERE v/uid/value = '{uid}'");
            assert_eq!(queried(&world, &aql, &id).await, !refused, "{uid}");
        }
        assert_eq!(queried(&world, COMPOSITIONS, &id).await, !refused);
        for version in [1, 2] {
            let read = named_read(&world, 0, mapped(&world), (&id, version)).await;
            assert_eq!(read, !refused, "the version {version}");
        }
    }
}

/// A draft without a template that brings a deleted composition back is judged by the
/// last one stated before the deletion (RM common master06 §Version Lifecycle).
#[tokio::test]
async fn a_draft_that_brings_a_deletion_back_is_judged_by_the_last_template_stated() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let id = world.ehrs[0].2[0].clone();
    states_template(&world, &id, 1, ABSENT).await;
    delete(&world, 0, &id).await;
    let audit = crate::fixtures::commit_audit("816", "restoration", "T");
    let restoring = json!({ "versions": [{
            "commit_audit": audit,
            "lifecycle_state": crate::fixtures::lifecycle("553"),
            "preceding_version_uid": { "value": format!("{id}::{DEFAULT_SYSTEM_ID}::2") },
            "data": composition("to be finished") }],
        "audit": crate::fixtures::commit_audit("251", "modification", "T") });
    world
        .svc
        .create_ehr_contribution(ehr, restoring)
        .await
        .expect("the draft brings the composition back");
    for refused in [false, true] {
        if refused {
            let covering = on_template("open", "restriction", "deny", ABSENT);
            world.settings(0, &covering).await;
        }
        assert_eq!(queried(&world, COMPOSITIONS, &id).await, !refused);
        assert_eq!(queried(&world, VERSIONS, &id).await, !refused);
        let read = named_read(&world, 0, mapped(&world), (&id, 3)).await;
        assert_eq!(read, !refused, "the draft");
    }
}

/// Makes the version `version` of the composition `id` one of `template`, and its
/// head row with it when it names that version.
async fn states_template(world: &World, id: &str, version: i32, template: &str) {
    for statement in [
        "INSERT INTO clinical.template_ref (template_id, provisioned) VALUES ($1, false) \
         ON CONFLICT DO NOTHING",
        "UPDATE clinical.version SET template_id = $1 WHERE vo_id = $2::uuid AND sys_version = $3",
        "UPDATE clinical.vo_head SET template_id = $1 \
         WHERE vo_id = $2::uuid AND trunk_head_sys_version = $3",
    ] {
        let mut query = sqlx::query(statement).bind(template);
        if statement.contains("$2") {
            query = query.bind(id).bind(version);
        }
        query
            .execute(&world.db.pool())
            .await
            .expect("the version is of the template");
    }
}

/// The two versions of the composition `id` of EHR `index`, the first of which a rule
/// covers and the second it does not, by every way that reads one.
async fn only_the_first_is_withheld(world: &World, index: usize, id: &str) {
    let ehr = world.ehrs[index].0;
    let vo = VoId(id.parse().expect("a composition id"));
    let [first, second] = [1, 2].map(|n| format!("{id}::{DEFAULT_SYSTEM_ID}::{n}"));
    for (uid, version, reads) in [(&first, 1, false), (&second, 2, true)] {
        let aql = format!("{VERSIONS} WHERE v/uid/value = '{uid}'");
        assert_eq!(queried(world, &aql, id).await, reads, "the query of {uid}");
        let read = named_read(world, index, mapped(world), (id, version)).await;
        assert_eq!(read, reads, "the named read of {uid}");
    }
    assert!(queried(world, COMPOSITIONS, id).await, "the latest one");
    assert!(!contributed(world, index, id).await, "the contribution");
    let run = world.svc.composition_revision_history(ehr, vo);
    let history = Box::pin(with_request_access(judged(world, index).await, run))
        .await
        .expect("the revision history")
        .body
        .to_string();
    assert!(!history.contains(&first), "the revision: {history}");
    assert!(history.contains(&second), "the latest revision: {history}");
    let spec =
        openehr_its::json::from_canonical_value(&crate::service_branching::all_versions_spec(ehr))
            .expect("an EXTRACT_SPEC");
    let run = world.svc.export_ehr_extracts(spec, &Unscoped);
    let extract = Box::pin(with_request_access(judged(world, index).await, run))
        .await
        .expect("the export")
        .to_string();
    assert!(extract.contains("the second"), "the latest content");
    assert!(!extract.contains("the first"), "the earlier content");
    let tags = tag_keys(world, index).await;
    assert!(tags.is_empty(), "the tag of the first: {tags:?}");
}

/// Tags the version `uid` of a composition of EHR `index`.
async fn tag(world: &World, index: usize, uid: &str) {
    let at = ferroehr::versioning::object_version_id::parse_uid_based_id(uid).expect("a target");
    let tag = crate::item_tag_fixture::ehr_tag("marked", None, None);
    world
        .svc
        .target_tags_replace(world.ehrs[index].0, at, "COMPOSITION", vec![tag], None)
        .await
        .expect("the tag");
    assert_eq!(tag_keys(world, index).await, ["marked"], "no rule");
}

/// An earlier version placed in an episode a restriction names is withheld, though
/// the latest one is placed in another or in none, and a request narrowed to an
/// episode reads no version of another one.
#[tokio::test]
async fn an_earlier_version_is_judged_by_its_own_episodes() {
    use crate::episode_placement::{episode, placed};
    for now in [Some("D-4"), None] {
        let mut world = Box::pin(World::new()).await;
        world.place(0, "C-17").await;
        world.place(0, "D-4").await;
        let ehr = world.ehrs[0].0;
        let created = world
            .svc
            .create_composition(
                ehr,
                uv(
                    &placed("the first", "433", &[episode(HOSPITAL, "C-17")]),
                    "249",
                    None,
                ),
            )
            .await
            .expect("the placed composition");
        let (id, first) = (created.vo_id.0.to_string(), created.version_uid());
        let items: Vec<Value> = now.iter().map(|id| episode(HOSPITAL, id)).collect();
        let moved = placed("the second", "433", &items);
        world
            .svc
            .update_composition(ehr, created.vo_id, uv(&moved, "251", Some(&first)))
            .await
            .expect("the moved version");
        tag(&world, 0, &first).await;
        let earlier = format!("{VERSIONS} WHERE v/uid/value = '{first}'");
        assert!(queried(&world, &earlier, &id).await, "no rule, no refusal");
        assert!(contributed(&world, 0, &id).await);

        for (narrowed, version, reads) in [
            ("C-17", 1, now.is_none()),
            ("D-4", 1, false),
            ("D-4", 2, true),
        ] {
            let access = || launched(&world, Some(narrowed));
            let case = format!("narrowed to {narrowed}, version {version}, now in {now:?}");
            let aql =
                format!("{VERSIONS} WHERE v/uid/value = '{id}::{DEFAULT_SYSTEM_ID}::{version}'");
            assert_eq!(
                queried_by(&world, access(), &aql, &id).await,
                reads,
                "{case}"
            );
        }
        let scope = json!({ "episodes": [{ "_type": "DV_IDENTIFIER",
            "issuer": HOSPITAL, "id": "C-17" }] });
        world.settings(0, &refusing(&scope)).await;
        only_the_first_is_withheld(&world, 0, &id).await;
    }
}

/// The episodes read off the content of a version are the ones its commit wrote to the
/// head row, also for an identifier beyond ASCII (#6413).
#[tokio::test]
async fn the_episodes_of_a_deleted_composition_are_those_it_was_placed_in() {
    use crate::episode_placement::{episode, placed};
    let named = ["C-17", "ü\"1"];
    for (refused, reads) in [(named[0], false), (named[1], false), ("D-4", true)] {
        let mut world = Box::pin(World::new()).await;
        for id in named {
            world.place(0, id).await;
        }
        let items = named.map(|id| episode(HOSPITAL, id));
        let created = world
            .svc
            .create_composition(
                world.ehrs[0].0,
                uv(&placed("placed", "433", &items), "249", None),
            )
            .await
            .expect("the placed composition");
        let id = created.vo_id.0.to_string();
        delete(&world, 0, &id).await;
        let scope = json!({ "episodes": [{ "_type": "DV_IDENTIFIER",
            "issuer": HOSPITAL, "id": refused }] });
        world.settings(0, &refusing(&scope)).await;
        assert_eq!(queried(&world, VERSIONS, &id).await, reads, "{refused}");
        let read = named_read(&world, 0, mapped(&world), (&id, 2)).await;
        assert_eq!(read, reads, "the deletion, {refused}");
    }
}

/// The instant the first version of `vo` was committed, as an RFC 3339 text.
async fn first_committed(pool: &sqlx::PgPool, vo: VoId) -> String {
    sqlx::query_scalar(
        "SELECT to_char(committed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
         FROM clinical.version WHERE vo_id = $1 AND sys_version = 1",
    )
    .bind(vo.0)
    .fetch_one(pool)
    .await
    .expect("the commit time")
}

/// A scope of the compositions of these tests recorded up to and with the instant
/// `until`.
fn recorded_until(until: &str) -> Value {
    json!({ "archetypes": [{ "_type": "ARCHETYPE_ID", "value": ENCOUNTER }],
        "recorded": { "_type": "DV_INTERVAL",
        "upper": { "_type": "DV_DATE_TIME", "value": until },
        "lower_unbounded": true, "upper_unbounded": false,
        "lower_included": false, "upper_included": true } })
}

/// An earlier version is judged by its own commit time.
#[tokio::test]
async fn an_earlier_version_is_judged_by_its_own_commit_time() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let created = world
        .svc
        .create_composition(ehr, uv(&composition("the first"), "249", None))
        .await
        .expect("the composition");
    let (vo, first) = (created.vo_id, created.version_uid());
    world
        .svc
        .update_composition(ehr, vo, uv(&composition("the second"), "251", Some(&first)))
        .await
        .expect("the update");
    tag(&world, 0, &first).await;
    let until = first_committed(&world.db.pool(), vo).await;
    world.settings(0, &refusing(&recorded_until(&until))).await;
    only_the_first_is_withheld(&world, 0, &vo.0.to_string()).await;
}

/// The feed withholds the event of an earlier version by its own commit time, and
/// serves that of the latest one.
#[tokio::test]
async fn the_feed_judges_an_earlier_version_by_its_own_commit_time() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let created = svc
        .create_composition(ehr, uv(&composition("the first"), "249", None))
        .await
        .expect("the composition");
    let contribution = contribution_of(&pool, created.vo_id.0).await;
    let update = uv(
        &composition("the second"),
        "251",
        Some(&created.version_uid()),
    );
    svc.update_composition(ehr, created.vo_id, update)
        .await
        .expect("the update");
    let before = crate::outbox_access::served(&svc, &system, 100).await;
    assert!(before.iter().any(|(_, c)| *c == contribution));

    let until = first_committed(&pool, created.vo_id).await;
    commit_settings(&svc, ehr, refusing(&recorded_until(&until))).await;
    let after = crate::outbox_access::served(&svc, &system, 100).await;
    let withheld: Vec<_> = before
        .iter()
        .filter(|event| !after.contains(event))
        .collect();
    assert_eq!(withheld.len(), 1, "the first version alone: {after:?}");
    assert_eq!(withheld[0].1, contribution);
}

/// An earlier version of a template a restriction names is withheld, though the
/// latest version is of another, and the latest one is served.
#[tokio::test]
async fn an_earlier_version_is_judged_by_its_own_template() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let id = world.ehrs[0].2[0].clone();
    let first = format!("{id}::{DEFAULT_SYSTEM_ID}::1");
    world
        .svc
        .update_composition(
            ehr,
            VoId(id.parse().expect("a composition id")),
            uv(&composition("changed"), "251", Some(&first)),
        )
        .await
        .expect("the update");
    states_template(&world, &id, 1, ABSENT).await;
    states_template(&world, &id, 2, "Invented.Other.v1").await;
    let earlier = format!("{VERSIONS} WHERE v/uid/value = '{first}'");
    assert!(queried(&world, &earlier, &id).await, "no rule, no refusal");
    assert!(contributed(&world, 0, &id).await);

    let covering = on_template("open", "restriction", "deny", ABSENT);
    world.settings(0, &covering).await;
    assert!(!queried(&world, &earlier, &id).await);
    assert!(!contributed(&world, 0, &id).await);
    let vo = VoId(id.parse().expect("a composition id"));
    let run = world.svc.composition_revision_history(ehr, vo);
    let history = Box::pin(with_request_access(judged(&world, 0).await, run))
        .await
        .expect("the revision history")
        .body
        .to_string();
    assert!(
        !history.contains(&first),
        "the revision is left out: {history}"
    );
    assert!(history.contains(&format!("{id}::{DEFAULT_SYSTEM_ID}::2")));
    assert!(
        queried(&world, COMPOSITIONS, &id).await,
        "the latest one stays"
    );
    assert!(exported(&world, 0, &id).await, "with its latest version");
}

/// A named read of a logical delete is judged by the content it deleted, and a tag of
/// a version by that version.
#[tokio::test]
async fn a_deletion_and_a_tag_are_judged_with_their_version() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    let first = format!("{id}::{DEFAULT_SYSTEM_ID}::1");
    let tagged =
        ferroehr::versioning::object_version_id::parse_uid_based_id(&first).expect("a version uid");
    let tag = crate::item_tag_fixture::ehr_tag("of-the-first", None, None);
    world
        .svc
        .target_tags_replace(world.ehrs[index].0, tagged, "COMPOSITION", vec![tag], None)
        .await
        .expect("the tag");
    delete(&world, index, &id).await;
    assert!(named_read(&world, index, mapped(&world), (&id, 2)).await);
    assert_eq!(tag_keys(&world, index).await, ["of-the-first"]);

    let covering = on_template("open", "restriction", "deny", ABSENT);
    world.settings(index, &covering).await;
    assert!(!named_read(&world, index, mapped(&world), (&id, 2)).await);
    assert_eq!(tag_keys(&world, index).await, Vec::<String>::new());
}

/// A tag of an earlier version of a template a restriction names is withheld, and
/// one of the object, whose latest version is of another, is served.
#[tokio::test]
async fn a_tag_of_an_earlier_version_is_judged_by_that_version() {
    let world = Box::pin(World::new()).await;
    let ehr = world.ehrs[0].0;
    let id = world.ehrs[0].2[0].clone();
    let first = format!("{id}::{DEFAULT_SYSTEM_ID}::1");
    let vo = VoId(id.parse().expect("a composition id"));
    world
        .svc
        .update_composition(ehr, vo, uv(&composition("changed"), "251", Some(&first)))
        .await
        .expect("the update");
    for (target, key) in [(first.as_str(), "version"), (id.as_str(), "object")] {
        let at =
            ferroehr::versioning::object_version_id::parse_uid_based_id(target).expect("a target");
        let tag = crate::item_tag_fixture::ehr_tag(key, None, None);
        world
            .svc
            .target_tags_replace(ehr, at, "COMPOSITION", vec![tag], None)
            .await
            .expect("the tag");
    }
    states_template(&world, &id, 1, ABSENT).await;
    states_template(&world, &id, 2, "Invented.Other.v1").await;
    assert_eq!(tag_keys(&world, 0).await, ["object", "version"]);
    let covering = on_template("open", "restriction", "deny", ABSENT);
    world.settings(0, &covering).await;
    assert_eq!(tag_keys(&world, 0).await, ["object"]);
}

/// A request narrowed to an episode reads the deletion of a composition of that
/// episode and its versions, and none of another episode.
#[tokio::test]
async fn a_request_narrowed_to_an_episode_keeps_its_deletions() {
    let mut world = Box::pin(World::new()).await;
    let own = world.place(0, "C-17").await;
    let other = world.place(0, "D-4").await;
    for id in [&own, &other] {
        delete(&world, 0, id).await;
    }
    let narrowed = || launched(&world, Some("C-17"));
    for (id, reads) in [(&own, true), (&other, false)] {
        assert_eq!(
            named_read(&world, 0, narrowed(), (id, 2)).await,
            reads,
            "the deletion of {id}"
        );
        for aql in [VERSIONS, COMMITS] {
            assert_eq!(
                queried_by(&world, narrowed(), aql, id).await,
                reads,
                "{aql}"
            );
        }
    }
}

/// A `composition-` scope on a template reads an imported composition of it, its
/// versions after a deletion too, and one on another template reads none.
#[tokio::test]
async fn a_smart_scope_reads_the_versions_of_its_template() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    for deleted in [false, true] {
        if deleted {
            delete(&world, index, &id).await;
        }
        for (template, reads) in [(ABSENT, true), ("Invented.Other.v1", false)] {
            let request = AqlQueryRequest {
                composition_reads: CompositionReads::of_patterns([template]),
                ..AqlQueryRequest::default()
            };
            let outcome = Box::pin(world.svc.execute_aql(VERSIONS, None, &request))
                .await
                .expect("the query runs");
            let rows = outcome.result_set.to_value().expect("a result set");
            assert_eq!(
                rows["rows"].to_string().contains(&id),
                reads,
                "{template}, deleted: {deleted}"
            );
        }
    }
}

/// The feed withholds the events of a composition a restriction names by template,
/// that of its import and that of its deletion.
#[tokio::test]
async fn the_feed_withholds_the_events_of_a_deleted_composition() {
    let db = testkit::db().await.expect("testkit database");
    let pool = db.pool();
    let (svc, _) = granted_feed(&pool).await;
    let system = Reader::new(CallerKind::System, None);
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let created = svc
        .create_composition(ehr, uv(&composition("hidden"), "249", None))
        .await
        .expect("the composition");
    for statement in [
        "INSERT INTO clinical.template_ref (template_id, provisioned) \
         VALUES ('Invented.Absent.v1', false)",
        "UPDATE clinical.version SET template_id = 'Invented.Absent.v1' \
         WHERE kind = 'COMPOSITION'",
        "UPDATE clinical.vo_head SET template_id = 'Invented.Absent.v1' \
         WHERE kind = 'COMPOSITION'",
    ] {
        sqlx::query(statement)
            .execute(&pool)
            .await
            .expect("the composition is of the template");
    }
    let contribution = contribution_of(&pool, created.vo_id.0).await;
    let covering = on_template("open", "restriction", "deny", ABSENT);
    commit_settings(&svc, ehr, covering).await;
    let before = crate::outbox_access::served(&svc, &system, 100).await;
    assert!(before.iter().all(|(_, c)| *c != contribution), "{before:?}");

    svc.delete_composition(
        ehr,
        &created.version_uid().parse().expect("a version uid"),
        crate::fixtures::deleting(None),
        &Unscoped,
    )
    .await
    .expect("the delete");
    let after = crate::outbox_access::served(&svc, &system, 100).await;
    assert_eq!(after, before, "neither the commit nor the deletion is told");
}
