// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! [`Capabilities`]: what one caller may do by the policy grants, resolved
//! once per request, and the reading of a grant's credentials.
//!
//! The REST layer resolves the caller's capabilities after authentication
//! and runs the request inside them, so a check anywhere in the request reads
//! them with [`Capabilities::current`]. A grant is an operation of
//! [`crate::party_binding::policy_mark::TERMINOLOGY`] a `CAPABILITY` of a `ROLE` the caller performs holds,
//! in force on the request's date and instant, of an operation
//! `[authz.grants] allowed` admits. No openEHR spec gives a capability an
//! authorization meaning: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): a capability's `credentials` \
              ITEM_TREE as the party version holds it"
)]

use std::future::Future;
use std::sync::Arc;

use serde_json::Value;
use uuid::Uuid;

use crate::party_binding::grants::caller::care_of::ProviderKey;
use crate::party_binding::grants::caller::facts::CallerFacts;
use crate::party_binding::grants::derive::walk;
use crate::party_binding::grants::operation::{
    NO_SUBJECT_NAMESPACE, Operation, ROLE, SCOPE, SCOPES,
};
use crate::party_binding::grants::store::CapabilityRow;
use crate::party_binding::policy_mark::coded;

/// Who a capability lookup is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor<'a> {
    /// A client, by the issuer of its token and its OAuth 2.0 `client_id`:
    /// the `ACTOR` carrying that client identifier.
    Client {
        /// The token issuer.
        issuer: &'a str,
        /// The token's client.
        client_id: &'a str,
    },
    /// A party by its container, such as the `PERSON` a login is bound to.
    Party(Uuid),
}

/// The state of a client `ACTOR`'s head (RM common
/// `master06-change_control_package.adoc` §Version Lifecycle, §Abandoned and
/// Inactive States).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientState {
    /// `532|complete|`.
    Complete,
    /// `553|incomplete|`.
    Incomplete,
    /// `800|inactive|`: the `ACTOR` holds no grant.
    Inactive,
    /// `801|abandoned|`: the `ACTOR` holds no grant.
    Abandoned,
}

impl ClientState {
    /// The state a `version_lifecycle_state` code names.
    pub(crate) fn of(code: &str) -> Self {
        match code {
            "553" => Self::Incomplete,
            "800" => Self::Inactive,
            "801" => Self::Abandoned,
            // NOTE: ck_binding_client_lifecycle_state admits only 532, 553, 800
            // and 801, so every other code is `532|complete|`.
            _ => Self::Complete,
        }
    }

    /// Whether an `ACTOR` in this state holds its grants.
    #[must_use]
    pub const fn grants(self) -> bool {
        matches!(self, Self::Complete | Self::Incomplete)
    }
}

/// The `ACTOR` a client identifier names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    /// The `ACTOR`'s container.
    pub party: Uuid,
    /// The state of its head.
    pub state: ClientState,
    /// The provider its acts-for relationship names; `None` when it names
    /// none.
    pub provider: Option<Provider>,
}

impl crate::memory::Weigh for Client {
    fn heap(&self) -> usize {
        use crate::memory::Weigh;
        self.provider
            .as_ref()
            .and_then(|provider| provider.identifier.as_ref())
            .map_or(0, Weigh::heap)
    }
}

/// The provider a client acts for: the party its acts-for
/// `PARTY_RELATIONSHIP` targets (RM demographic
/// `master02-demographic_package.adoc` §Party Relationships).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// The target's container.
    pub party: Uuid,
    /// The identifier the target `ORGANISATION` carries, `(issuer, id)`, by
    /// which an access record names it; `None` when it carries none.
    pub identifier: Option<(String, String)>,
}

impl Provider {
    /// Its identifier as a care relationship's `provider` names it, by
    /// issuer and id; `None` when it carries none.
    #[must_use]
    pub fn key(&self) -> Option<ProviderKey> {
        let (issuer, id) = self.identifier.clone()?;
        Some(ProviderKey::new(issuer, id))
    }
}

/// One grant in force: an operation a `CAPABILITY` of a `ROLE` grants.
#[derive(Clone, PartialEq)]
pub struct Grant {
    operation: Operation,
    role: Uuid,
    credentials: Option<Arc<Value>>,
    held: Arc<[String]>,
}

impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("operation", &self.operation)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl Grant {
    /// The grant of `operation` by the `ROLE` `role`, holding `credentials`.
    pub(crate) fn new(operation: Operation, role: Uuid, credentials: Option<Arc<Value>>) -> Self {
        let held = held(operation, credentials.as_deref());
        Self {
            operation,
            role,
            credentials,
            held,
        }
    }

    /// The grant of `operation` a stored capability `row` holds, sharing what
    /// the row's credentials give with every grant built from it.
    pub(crate) fn of_row(operation: Operation, row: &CapabilityRow) -> Self {
        Self {
            operation,
            role: row.role_id,
            credentials: row.credentials.clone(),
            held: Arc::clone(&row.held),
        }
    }

    /// The operation granted.
    #[must_use]
    pub fn operation(&self) -> Operation {
        self.operation
    }

    /// The container of the `ROLE` that carries it.
    #[must_use]
    pub fn role(&self) -> Uuid {
        self.role
    }

    /// Its credentials, read by the elements the draft access terminology names.
    #[must_use]
    pub fn credentials(&self) -> Credentials<'_> {
        Credentials(self.credentials.as_deref())
    }

    /// The roles an [`Operation::HoldRoles`] grant gives a Basic user, or the
    /// scopes an [`Operation::HoldScopes`] grant gives, trimmed and without
    /// the blank ones; empty for any other operation.
    #[must_use]
    pub fn held(&self) -> &[String] {
        &self.held
    }
}

/// What a grant of `operation` holding `credentials` gives a Basic user
/// ([`Grant::held`]), read once from the credentials tree.
pub(crate) fn held(operation: Operation, credentials: Option<&Value>) -> Arc<[String]> {
    let code = match operation {
        Operation::HoldRoles => ROLE,
        Operation::HoldScopes => SCOPE,
        _ => return Arc::default(),
    };
    Credentials(credentials)
        .texts(code)
        .into_iter()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The `credentials` of a grant, or one `CLUSTER` of them, read by the
/// elements [`crate::party_binding::policy_mark::TERMINOLOGY`] names.
///
/// An element or a cluster is read by the code of its `name`, a
/// `DV_CODED_TEXT` of the draft access terminology, wherever it sits in the
/// tree, so a check reads a grant's scope (such as `template` or `facility`)
/// in any archetype that codes it.
#[derive(Debug, Clone, Copy)]
pub struct Credentials<'a>(Option<&'a Value>);

impl<'a> Credentials<'a> {
    /// The credentials tree `tree`, `None` for a capability without one.
    #[must_use]
    pub fn of(tree: Option<&'a Value>) -> Self {
        Self(tree)
    }

    /// The items below this tree whose `name` is `code`, in document order.
    #[must_use]
    pub fn named(self, code: &str) -> Vec<&'a Value> {
        let mut out = Vec::new();
        if let Some(tree) = self.0.and_then(|tree| tree.get("items")) {
            walk(tree, &mut |item| {
                if item.get("name").and_then(coded).as_deref() == Some(code) {
                    out.push(item);
                }
            });
        }
        out
    }

    /// The `value` of each element `code` names.
    fn values(self, code: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
        self.named(code)
            .into_iter()
            .filter_map(|item| item.get("value"))
    }

    /// The text of each `DV_TEXT` or `DV_CODED_TEXT` element `code` names,
    /// such as the templates a grant writes (`template`).
    #[must_use]
    pub fn texts(self, code: &str) -> Vec<&'a str> {
        self.values(code)
            .filter_map(|value| value.get("value").and_then(Value::as_str))
            .collect()
    }

    /// What each element `code` names identifies: the text of a `DV_TEXT` or
    /// `DV_CODED_TEXT` value, or the `id` of a `DV_IDENTIFIER` value, trimmed,
    /// such as the origin of a [`Operation::DataOrigin`] grant.
    #[must_use]
    pub fn identified(self, code: &str) -> Vec<&'a str> {
        self.values(code)
            .filter_map(|value| {
                value
                    .get("value")
                    .or_else(|| value.get("id"))
                    .and_then(Value::as_str)
            })
            .map(str::trim)
            .collect()
    }

    /// The issuer and id of each `DV_IDENTIFIER` element `code` names that
    /// carries both, trimmed, such as the providers of a
    /// [`Operation::WriteCareRelationship`] grant; an identifier without an
    /// issuer names none.
    #[must_use]
    pub fn identifiers(self, code: &str) -> Vec<ProviderKey> {
        self.values(code)
            .filter(|value| value.get("_type").and_then(Value::as_str) == Some("DV_IDENTIFIER"))
            .filter_map(|value| {
                let text = |key: &str| {
                    value
                        .get(key)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                };
                Some(ProviderKey::new(text("issuer")?, text("id")?))
            })
            .collect()
    }

    /// The code of each `DV_CODED_TEXT` element `code` names.
    #[must_use]
    pub fn codes(self, code: &str) -> Vec<&'a str> {
        self.values(code)
            .filter_map(|value| value.get("defining_code")?.get("code_string")?.as_str())
            .collect()
    }

    /// The word of each element `code` names: the `code_string` of a
    /// `DV_CODED_TEXT` in any terminology, the `value` of a `DV_TEXT`.
    #[must_use]
    pub fn words(self, code: &str) -> Vec<&'a str> {
        self.values(code)
            .filter_map(|value| {
                value
                    .get("defining_code")
                    .and_then(|code| code.get("code_string"))
                    .or_else(|| value.get("value"))
                    .and_then(Value::as_str)
            })
            .collect()
    }

    /// The magnitude of the first `DV_COUNT` element `code` names.
    #[must_use]
    pub fn count(self, code: &str) -> Option<i64> {
        self.values(code)
            .find_map(|value| value.get("magnitude").and_then(Value::as_i64))
    }

    /// The value of the first `DV_BOOLEAN` element `code` names.
    #[must_use]
    pub fn boolean(self, code: &str) -> Option<bool> {
        self.values(code)
            .find_map(|value| value.get("value").and_then(Value::as_bool))
    }

    /// Each `CLUSTER` `code` names, read the same way, such as a facility.
    #[must_use]
    pub fn clusters(self, code: &str) -> Vec<Credentials<'a>> {
        self.named(code)
            .into_iter()
            .filter(|item| item.get("items").is_some())
            .map(|item| Credentials(Some(item)))
            .collect()
    }
}

/// What one caller may do: the `ACTOR` its client identifier names, the
/// grants in force on the request, and the caller facts the access
/// evaluator reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Capabilities {
    client: Option<Arc<Client>>,
    grants: Vec<Grant>,
    facts: CallerFacts,
}

impl Capabilities {
    /// The capabilities of the client `client` or of a party, holding
    /// `grants` and no caller facts.
    pub(crate) fn new(client: Option<Arc<Client>>, grants: Vec<Grant>) -> Self {
        Self {
            client,
            grants,
            facts: CallerFacts::default(),
        }
    }

    /// These capabilities holding the caller facts `facts`.
    #[must_use]
    pub(crate) fn with_facts(mut self, facts: CallerFacts) -> Self {
        self.facts = facts;
        self
    }

    /// These capabilities of a caller that also acts for `provider`, the
    /// deployment's provider a bound person acts for, which a care
    /// relationship's `provider` names (draft access control decision
    /// procedure, Terms).
    #[must_use]
    pub fn acting_for(mut self, provider: Option<ProviderKey>) -> Self {
        self.facts = self.facts.with_providers(provider);
        self
    }

    /// The grants of `operation` among these alone, of no client and with no
    /// caller facts.
    #[must_use]
    pub fn only(&self, operation: Operation) -> Self {
        Self::new(None, self.of(operation).cloned().collect())
    }

    /// The caller's roles and care teams in force
    /// on the request.
    #[must_use]
    pub fn facts(&self) -> &CallerFacts {
        &self.facts
    }

    /// The capabilities of the caller of the running request; none outside
    /// a request, for a caller who is no client and binds to no party, and
    /// for one nothing grants an operation.
    #[must_use]
    pub fn current() -> Arc<Self> {
        crate::request_scope::read(|scope| scope.capabilities.clone())
            .flatten()
            .unwrap_or_default()
    }

    /// The `ACTOR` the caller's client identifier names; `None` for a party,
    /// or a client no `ACTOR` carries.
    #[must_use]
    pub fn client(&self) -> Option<&Client> {
        self.client.as_deref()
    }

    /// Every grant in force.
    #[must_use]
    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    /// The grants in force of `operation`.
    pub fn of(&self, operation: Operation) -> impl Iterator<Item = &Grant> {
        self.grants
            .iter()
            .filter(move |grant| grant.operation == operation)
    }

    /// Whether a grant of `operation` is in force.
    #[must_use]
    pub fn holds(&self, operation: Operation) -> bool {
        self.of(operation).next().is_some()
    }

    /// Whether one grant of `operation` in force covers every EHR subject of
    /// `subjects`, each the namespace of `EHR_STATUS.subject.external_ref` or
    /// `None` for a subject with none: a namespace by a `subject_namespace`
    /// element naming it, `None` by one holding [`NO_SUBJECT_NAMESPACE`].
    /// Never for no subject, so a grant reaches only the EHRs it names.
    #[must_use]
    pub fn covers(&self, operation: Operation, subjects: &[Option<&str>]) -> bool {
        !subjects.is_empty()
            && self.of(operation).any(|grant| {
                let scope = SubjectScope::of(grant.credentials());
                subjects.iter().all(|subject| scope.covers(*subject))
            })
    }
}

/// The EHR subjects one grant's `subject_namespace` elements cover.
struct SubjectScope<'a> {
    /// The namespaces its text elements name.
    named: Vec<&'a str>,
    /// Whether an element holds [`NO_SUBJECT_NAMESPACE`].
    unnamed: bool,
}

impl<'a> SubjectScope<'a> {
    /// The scope of `credentials`: an element whose value is the coded
    /// [`NO_SUBJECT_NAMESPACE`] names no namespace by its text.
    fn of(credentials: Credentials<'a>) -> Self {
        let mut scope = Self {
            named: Vec::new(),
            unnamed: false,
        };
        for value in credentials.values(SCOPES[2]) {
            if coded(value).as_deref() == Some(NO_SUBJECT_NAMESPACE) {
                scope.unnamed = true;
            } else if let Some(text) = value.get("value").and_then(Value::as_str) {
                scope.named.push(text);
            }
        }
        scope
    }

    /// Whether it covers an EHR whose subject namespace is `subject`.
    fn covers(&self, subject: Option<&str>) -> bool {
        subject.map_or(self.unnamed, |namespace| self.named.contains(&namespace))
    }
}

/// Runs `fut` as a request whose caller has `capabilities`, which
/// [`Capabilities::current`] reads.
pub fn with_capabilities<F: Future>(
    capabilities: Arc<Capabilities>,
    fut: F,
) -> impl Future<Output = F::Output> {
    crate::request_scope::overriding(move |scope| scope.capabilities = Some(capabilities), fut)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::party_binding::policy_mark::TERMINOLOGY;

    fn named(code: &str, value: &Value) -> Value {
        json!({"_type": "ELEMENT", "archetype_node_id": "at1",
               "name": {"_type": "DV_CODED_TEXT", "value": code,
                        "defining_code": {"terminology_id": {"value": TERMINOLOGY},
                                          "code_string": code}},
               "value": value})
    }

    #[test]
    fn credentials_read_by_coded_name_anywhere_and_through_a_cluster() {
        let mut facility = named("facility", &Value::Null);
        facility["items"] = json!([named(
            "subject_namespace",
            &json!({"_type": "DV_TEXT", "value": "urn:x"})
        )]);
        let tree = json!({"_type": "ITEM_TREE", "items": [
            named("template", &json!({"_type": "DV_TEXT", "value": "T.v1"})),
            {"_type": "CLUSTER", "items": [named("template", &json!({"_type": "DV_TEXT", "value": "U.v1"}))]},
            facility,
            {"_type": "ELEMENT", "name": {"_type": "DV_TEXT", "value": "template"},
             "value": {"_type": "DV_TEXT", "value": "not coded"}}
        ]});
        let grant = Grant::new(Operation::ImportEhr, Uuid::nil(), Some(Arc::new(tree)));
        let credentials = grant.credentials();
        assert_eq!(credentials.texts("template"), vec!["T.v1", "U.v1"]);
        assert_eq!(credentials.identified("template"), vec!["T.v1", "U.v1"]);
        let [facility] = credentials.clusters("facility")[..] else {
            panic!("one facility");
        };
        assert_eq!(facility.texts("subject_namespace"), vec!["urn:x"]);
        assert_eq!(
            Grant::new(Operation::ImportEhr, Uuid::nil(), None)
                .credentials()
                .texts("template"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn a_held_grant_gives_its_trimmed_texts_read_once_with_its_row() {
        let tree = Arc::new(json!({"_type": "ITEM_TREE", "items": [
            named(ROLE, &json!({"_type": "DV_TEXT", "value": " Nurse "})),
            named(ROLE, &json!({"_type": "DV_TEXT", "value": "  "})),
            named(SCOPE, &json!({"_type": "DV_TEXT", "value": "user/ehr.r"}))
        ]}));
        let roles = Grant::new(Operation::HoldRoles, Uuid::nil(), Some(Arc::clone(&tree)));
        assert_eq!(roles.held(), ["Nurse"]);
        let scopes = Grant::new(Operation::HoldScopes, Uuid::nil(), Some(Arc::clone(&tree)));
        assert_eq!(scopes.held(), ["user/ehr.r"]);
        let other = Grant::new(Operation::ImportEhr, Uuid::nil(), Some(Arc::clone(&tree)));
        let none: &[String] = &[];
        assert_eq!(other.held(), none);
        let term = crate::party_binding::grants::store::Term {
            lifecycle_state: "532".to_owned(),
            role_dates: None,
            dates: None,
            not_before: None,
            not_after: None,
        };
        let row = CapabilityRow::new(
            Uuid::nil(),
            Uuid::nil(),
            Operation::HoldRoles.code().to_owned(),
            term,
            Some(tree),
        );
        let first = Grant::of_row(Operation::HoldRoles, &row);
        assert_eq!(first, roles);
        assert!(
            std::ptr::eq(
                first.held(),
                Grant::of_row(Operation::HoldRoles, &row).held()
            ),
            "every grant of the row shares what it gives"
        );
    }

    #[test]
    fn only_one_operation_is_kept_without_client_or_facts() {
        let client = Client {
            party: Uuid::nil(),
            state: ClientState::Complete,
            provider: None,
        };
        let held = Capabilities::new(
            Some(Arc::new(client)),
            vec![
                Grant::new(Operation::HoldScopes, Uuid::nil(), None),
                Grant::new(Operation::HoldRoles, Uuid::nil(), None),
                Grant::new(Operation::AccessService, Uuid::nil(), None),
            ],
        )
        .acting_for(Some(ProviderKey::new("urn:x", "hospital")));
        let only = held.only(Operation::HoldScopes);
        assert_eq!(
            only,
            Capabilities::new(
                None,
                vec![Grant::new(Operation::HoldScopes, Uuid::nil(), None)]
            )
        );
    }

    #[tokio::test]
    async fn the_current_capabilities_are_the_requests() {
        assert_eq!(*Capabilities::current(), Capabilities::default());
        let granted = Arc::new(Capabilities::new(
            None,
            vec![Grant::new(Operation::ReadSubjectAudit, Uuid::nil(), None)],
        ));
        let held = with_capabilities(Arc::clone(&granted), async {
            Capabilities::current().holds(Operation::ReadSubjectAudit)
        })
        .await;
        assert!(held);
    }
}
