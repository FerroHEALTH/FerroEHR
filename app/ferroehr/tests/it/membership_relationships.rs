// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Memberships stored one by one (#7192): the draft access control package
//! stores every coded relationship as a `PARTY_RELATIONSHIP` of its own (The
//! Relationship Store, AC-7), so a `member_of` written on its own resource and
//! one held in a party update are one stored form with one caller fact, and
//! the upgrade step moves the memberships an older store holds in its party
//! versions, once. Our own design over that package.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::care_writer_scope::{party_ref, person, relate, replica, rostered, update_person, ward};
use crate::fixtures::{if_match, object};
use crate::policy_fixtures::{
    CARE_PROVIDER, care_provider, care_writer, create, granted, provider_team,
};
use crate::whole_repository::WholeRepository as _;
use ferroehr::ids::VoId;
use ferroehr::service::FerroEhrService;
use ferroehr::service::demographic::types::PartyKind;

/// The membership `rostered` gives `member` of `team`, as a relationship of
/// its own.
fn membership(member: VoId, team: VoId) -> Value {
    rostered("", member, team)["relationships"][0].clone()
}

/// The containers of the relationships whose source is `source`.
async fn relationships_of(pool: &sqlx::PgPool, source: VoId) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT DISTINCT vo_id FROM party.version WHERE kind = 'PARTY_RELATIONSHIP' \
         AND body::jsonb #>> '{source,id,value}' = $1 ORDER BY 1",
    )
    .bind(source.to_string())
    .fetch_all(pool)
    .await
    .expect("the relationships read")
}

/// The body of the head of `vo`.
async fn head_body(pool: &sqlx::PgPool, vo: VoId) -> Value {
    let body: String = sqlx::query_scalar(
        "SELECT v.body FROM party.vo_head h JOIN party.version v \
           ON v.tier = h.tier AND v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1",
    )
    .bind(vo.0)
    .fetch_one(pool)
    .await
    .expect("the head reads");
    serde_json::from_str(&body).expect("a JSON body")
}

/// The care teams `member` is a member of today, by their containers.
async fn teams(svc: &FerroEhrService, member: VoId) -> Vec<Uuid> {
    svc.grants().refresh().await.expect("the copy reads");
    svc.grants()
        .facts_of(member.0, jiff::Timestamp::now())
        .care_teams()
        .iter()
        .map(ferroehr::party_binding::grants::caller::CareTeam::team)
        .collect()
}

#[tokio::test]
async fn a_standalone_and_an_inline_membership_are_one_stored_form_with_one_fact() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let (adt, _) = granted(&svc, "adt", &[care_writer()]).await;
    let hospital = care_provider(&svc, CARE_PROVIDER).await;
    let (team, _) = provider_team(&svc, hospital, &ward("Cardiology")).await;
    let (alone, _) = create(&svc, PartyKind::Person, &person("Dr A"))
        .await
        .expect("the professional commits");
    let (held, uid) = create(&svc, PartyKind::Person, &person("Dr H"))
        .await
        .expect("the professional commits");
    relate(&svc, ("adt", adt), &membership(alone, team))
        .await
        .expect("a standalone membership commits");
    update_person(
        &svc,
        Some(("adt", adt)),
        (held, &uid),
        &rostered("Dr H", held, team),
    )
    .await
    .expect("a membership held in the PERSON commits");
    let pool = db.pool();
    for member in [alone, held] {
        assert_eq!(relationships_of(&pool, member).await.len(), 1, "{member}");
        assert!(
            head_body(&pool, member)
                .await
                .get("relationships")
                .is_none(),
            "the PERSON holds no membership"
        );
        assert_eq!(teams(&svc, member).await, vec![team.0], "{member}");
    }
}

#[tokio::test]
async fn a_groups_membership_held_in_its_version_is_stored_on_its_own() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    granted(&svc, "adt", &[care_writer()]).await;
    let hospital = care_provider(&svc, CARE_PROVIDER).await;
    let (team, uid) = create(&svc, PartyKind::Group, &ward("Cardiology"))
        .await
        .expect("the GROUP commits");
    let mut belongs = membership(team, hospital);
    belongs["source"] = party_ref("GROUP", team);
    belongs["target"] = party_ref("ORGANISATION", hospital);
    let mut body = ward("Cardiology");
    body["relationships"] = json!([belongs]);
    let mut write =
        ferroehr::service::version_update::WriteRequest::new(crate::typed_body::typed(&body));
    write.lifecycle_state = Some("532".to_owned());
    write.preceding = Some(uid.parse().expect("an OBJECT_VERSION_ID"));
    crate::policy_fixtures::as_admin(async {
        Box::pin(svc.party_update(
            PartyKind::Group,
            object(team.to_string()),
            if_match(&uid),
            write,
        ))
        .await
    })
    .await
    .expect("the GROUP's membership commits");
    let pool = db.pool();
    assert_eq!(relationships_of(&pool, team).await.len(), 1);
    assert!(head_body(&pool, team).await.get("relationships").is_none());
    svc.grants().refresh().await.expect("the copy reads");
    assert_eq!(
        svc.grants().memberships(team.0, jiff::Timestamp::now()),
        vec![hospital.0],
        "the GROUP belongs to the ORGANISATION"
    );
}

#[tokio::test]
async fn the_upgrade_step_moves_the_memberships_a_party_version_holds_once() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let hospital = care_provider(&svc, CARE_PROVIDER).await;
    let (team, _) = provider_team(&svc, hospital, &ward("Cardiology")).await;
    let (member, _) = create(&svc, PartyKind::Person, &person("Dr M"))
        .await
        .expect("the professional commits");
    let pool = db.pool();
    plant(&pool, member, team).await;
    assert!(
        teams(&svc, member).await.is_empty(),
        "no fact before the step"
    );
    assert_eq!(
        svc.store_memberships_apart().await.expect("the step runs"),
        1,
        "one party moved"
    );
    assert_eq!(relationships_of(&pool, member).await.len(), 1);
    assert!(
        head_body(&pool, member)
            .await
            .get("relationships")
            .is_none()
    );
    assert_eq!(teams(&svc, member).await, vec![team.0]);
    let pending: i64 = sqlx::query_scalar("SELECT count(*) FROM party.party_pending_step")
        .fetch_one(&pool)
        .await
        .expect("the steps read");
    assert_eq!(pending, 0, "the step completed");
    assert_eq!(
        svc.store_memberships_apart()
            .await
            .expect("the step runs again"),
        0,
        "a completed step moves nothing"
    );
    sqlx::query("INSERT INTO party.party_pending_step (step) VALUES ('memberships_apart')")
        .execute(&pool)
        .await
        .expect("the step is pending again");
    assert_eq!(
        svc.store_memberships_apart()
            .await
            .expect("the step runs again"),
        0,
        "a moved party holds no membership to move"
    );
    assert_eq!(relationships_of(&pool, member).await.len(), 1);
}

/// Plants in the head of the `PERSON` `member` the membership of `team` an
/// older store held there, as `rostered` writes it.
async fn plant(pool: &sqlx::PgPool, member: VoId, team: VoId) {
    sqlx::query(
        "UPDATE party.version v SET body = $2 FROM party.vo_head h \
         WHERE h.vo_id = $1 AND v.tier = h.tier AND v.vo_id = h.vo_id \
           AND v.sys_version = h.trunk_head_sys_version",
    )
    .bind(member.0)
    .bind(rostered("Dr M", member, team).to_string())
    .execute(pool)
    .await
    .expect("the membership is planted");
}

/// A membership its member wrote into its own `PERSON` admits nothing, and
/// still admits nothing once the step moved it: the moved relationship keeps
/// the writer of the version that held it.
#[tokio::test]
async fn a_moved_membership_keeps_its_writer_so_a_self_written_one_admits_nothing() {
    let db = testkit::db().await.expect("testkit database");
    let svc = replica(&db).await;
    let hospital = care_provider(&svc, CARE_PROVIDER).await;
    let (team, _) = provider_team(&svc, hospital, &ward("Cardiology")).await;
    let (member, _) = create(&svc, PartyKind::Person, &person("Dr M"))
        .await
        .expect("the professional commits");
    let pool = db.pool();
    plant(&pool, member, team).await;
    // The older store's version was the member's own commit.
    let committer = json!({ "_type": "PARTY_IDENTIFIED", "name": "Dr M",
                            "external_ref": party_ref("PERSON", member) });
    sqlx::query(
        "UPDATE party.commit_audit_facts f SET committer = $2 FROM party.vo_head h \
         JOIN party.version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
              AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.vo_id = $1 AND f.id = v.commit_audit_id",
    )
    .bind(member.0)
    .bind(committer)
    .execute(&pool)
    .await
    .expect("the committer is planted");
    assert_eq!(
        svc.store_memberships_apart().await.expect("the step runs"),
        1
    );
    assert_eq!(relationships_of(&pool, member).await.len(), 1);
    let writers: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT writer_id FROM party.binding_caller_fact \
         WHERE party_id = $1 AND kind = 'member_of'",
    )
    .bind(member.0)
    .fetch_all(&pool)
    .await
    .expect("the facts read");
    assert_eq!(
        writers,
        vec![Some(member.0)],
        "the writer of the held version"
    );
    assert!(
        teams(&svc, member).await.is_empty(),
        "a membership its member wrote admits nothing"
    );
    svc.refill_binding_table().await.expect("the refill runs");
    let refilled: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT writer_id FROM party.binding_caller_fact \
         WHERE party_id = $1 AND kind = 'member_of'",
    )
    .bind(member.0)
    .fetch_all(&pool)
    .await
    .expect("the facts read");
    assert_eq!(refilled, writers, "a refill reads the carried writer");
}

/// An archive written before holds memberships in their member's version:
/// loading it stores them as relationships of their own.
#[tokio::test]
async fn a_loaded_archive_stores_its_memberships_on_their_own() {
    let (_src_db, src_pool, source) = crate::admin_fixture::repository().await;
    let (_dst_db, dst_pool, target) = crate::admin_fixture::repository().await;
    let (team, _) = create(&source, PartyKind::Group, &ward("Cardiology"))
        .await
        .expect("the GROUP commits");
    let (member, _) = create(&source, PartyKind::Person, &person("Dr M"))
        .await
        .expect("the professional commits");
    plant(&src_pool, member, team).await;
    let dir = crate::admin_fixture::archive_dir();
    let exported = source
        .export_ehrs(
            dir.clone(),
            ferroehr::service::admin::types::ExportSpec::canonical_json(64),
        )
        .await
        .expect("export");
    assert!(exported.is_empty(), "{exported:?}");
    let loaded = target.load_ehrs(dir).await.expect("load");
    assert!(loaded.is_empty(), "{loaded:?}");
    assert_eq!(relationships_of(&dst_pool, member).await.len(), 1);
    assert!(
        head_body(&dst_pool, member)
            .await
            .get("relationships")
            .is_none()
    );
    assert_eq!(teams(&target, member).await, vec![team.0]);
}
