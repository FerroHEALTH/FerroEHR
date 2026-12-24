// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The RBAC gate decision.

use crate::extensions::access::authz::classify::OperationClass;
use crate::overview::error::RestError;
use crate::overview::problem::Detail;
use ferroehr::config::authz::RbacConfig;
use openehr_its::rest::runtime::ApiError;

/// The outcome of the RBAC gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RbacDecision {
    /// The caller may proceed.
    Allow,
    /// The caller is forbidden.
    Deny(Denial),
}

/// Why the RBAC gate refuses a caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denial {
    /// The human-readable reason, the `detail` of the `403`.
    pub reason: String,
    /// The role the operation needs, as the configuration names it; `None`
    /// when the refusal is not for want of one named role.
    pub required_role: Option<String>,
}

impl Denial {
    /// A refusal for `reason` that names no role the caller lacks.
    fn unnamed(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            required_role: None,
        }
    }

    /// The `403` of this denial for a caller holding `roles`. For want of a
    /// named role it carries that role and the caller's own as additional
    /// details (#8124).
    #[must_use]
    pub fn into_error(self, roles: &[String]) -> RestError {
        let error = RestError::from(ApiError::Forbidden(self.reason));
        match self.required_role {
            Some(required) => error
                .with_detail(Detail::RequiredRole(required))
                .with_detail(Detail::Roles(roles.to_vec())),
            None => error,
        }
    }
}

/// Whether a caller holding `roles` may run an operation of `class`.
///
/// When `rbac.enabled` is `false` every class is allowed (auth-only
/// behaviour). Role matching is ASCII-case-insensitive. A question with no
/// refusal to answer asks this, which builds none.
#[must_use]
pub fn admits(class: OperationClass, roles: &[String], rbac: &RbacConfig) -> bool {
    !rbac.enabled
        || match class {
            OperationClass::Public | OperationClass::Authenticated => true,
            OperationClass::Clinical => !roles.is_empty(),
            OperationClass::Admin => roles
                .iter()
                .any(|role| role.eq_ignore_ascii_case(&rbac.admin_role)),
        }
}

/// Gate an operation class against the caller's roles and the RBAC config
/// ([`admits`]), naming why it refuses.
#[must_use]
pub fn authorize(class: OperationClass, roles: &[String], rbac: &RbacConfig) -> RbacDecision {
    if admits(class, roles, rbac) {
        return RbacDecision::Allow;
    }
    RbacDecision::Deny(match class {
        OperationClass::Admin => Denial {
            reason: format!("operation requires the '{}' role", rbac.admin_role),
            required_role: Some(rbac.admin_role.clone()),
        },
        OperationClass::Public | OperationClass::Authenticated | OperationClass::Clinical => {
            Denial::unnamed("operation requires an authenticated principal with at least one role")
        }
    })
}

/// The read-only restriction: refuse a principal carrying the read-only role
/// on every write operation, even when it also holds granting roles (a
/// restriction overrides a grant).
// NOTE: no openEHR spec governs this — our own design/extension; ITS-REST
// mandates no authorization scheme.
#[must_use]
pub fn authorize_readonly(is_write: bool, roles: &[String], rbac: &RbacConfig) -> RbacDecision {
    if !rbac.enabled || !is_write {
        return RbacDecision::Allow;
    }
    let carries_readonly = roles
        .iter()
        .any(|r| r.eq_ignore_ascii_case(&rbac.readonly_role));
    if carries_readonly {
        RbacDecision::Deny(Denial::unnamed(format!(
            "principal carries the read-only role '{}' — write operations are forbidden",
            rbac.readonly_role
        )))
    } else {
        RbacDecision::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rbac_disabled_allows_everything() {
        let rbac = RbacConfig {
            enabled: false,
            ..RbacConfig::default()
        };
        assert_eq!(
            authorize(OperationClass::Admin, &[], &rbac),
            RbacDecision::Allow
        );
    }

    #[test]
    fn admin_class_requires_admin_role() {
        let rbac = RbacConfig::default();
        assert_eq!(
            authorize(OperationClass::Admin, &["USER".to_owned()], &rbac),
            RbacDecision::Deny(Denial {
                reason: "operation requires the 'ADMIN' role".to_owned(),
                required_role: Some("ADMIN".to_owned()),
            })
        );
        assert_eq!(
            authorize(OperationClass::Admin, &["ADMIN".to_owned()], &rbac),
            RbacDecision::Allow
        );
    }

    /// A caller without any role, and a read-only caller on a write, lack no
    /// one role the refusal could name.
    #[test]
    fn a_refusal_for_no_named_role_names_none() {
        let rbac = RbacConfig::default();
        for decision in [
            authorize(OperationClass::Clinical, &[], &rbac),
            authorize_readonly(true, &["READONLY".to_owned()], &rbac),
        ] {
            assert!(
                matches!(
                    &decision,
                    RbacDecision::Deny(Denial {
                        required_role: None,
                        ..
                    })
                ),
                "got {decision:?}"
            );
        }
    }

    #[test]
    fn clinical_requires_a_role() {
        let rbac = RbacConfig::default();
        assert!(matches!(
            authorize(OperationClass::Clinical, &[], &rbac),
            RbacDecision::Deny(_)
        ));
        assert_eq!(
            authorize(OperationClass::Clinical, &["USER".to_owned()], &rbac),
            RbacDecision::Allow
        );
    }

    #[test]
    fn readonly_role_denies_writes_allows_reads() {
        let rbac = RbacConfig::default();
        let readonly = &["READONLY".to_owned()];
        // A write is refused for a read-only principal.
        assert!(matches!(
            authorize_readonly(true, readonly, &rbac),
            RbacDecision::Deny(_)
        ));
        // A read is permitted.
        assert_eq!(
            authorize_readonly(false, readonly, &rbac),
            RbacDecision::Allow
        );
    }

    #[test]
    fn readonly_role_matches_case_insensitively() {
        let rbac = RbacConfig::default();
        assert!(matches!(
            authorize_readonly(true, &["readonly".to_owned()], &rbac),
            RbacDecision::Deny(_)
        ));
    }

    #[test]
    fn readonly_restriction_overrides_grants() {
        // The read-only role denies a write even alongside ADMIN + USER.
        let rbac = RbacConfig::default();
        let roles = &["ADMIN".to_owned(), "USER".to_owned(), "READONLY".to_owned()];
        assert!(matches!(
            authorize_readonly(true, roles, &rbac),
            RbacDecision::Deny(_)
        ));
    }

    #[test]
    fn readonly_gate_inert_when_rbac_disabled() {
        let rbac = RbacConfig {
            enabled: false,
            ..RbacConfig::default()
        };
        assert_eq!(
            authorize_readonly(true, &["READONLY".to_owned()], &rbac),
            RbacDecision::Allow
        );
    }

    #[test]
    fn non_readonly_principal_may_write() {
        let rbac = RbacConfig::default();
        assert_eq!(
            authorize_readonly(true, &["USER".to_owned()], &rbac),
            RbacDecision::Allow
        );
        // No roles at all is not read-only either (the class gate handles that).
        assert_eq!(authorize_readonly(true, &[], &rbac), RbacDecision::Allow);
    }

    #[test]
    fn custom_readonly_role_name() {
        let rbac = RbacConfig {
            readonly_role: "VIEWER".to_owned(),
            ..RbacConfig::default()
        };
        assert!(matches!(
            authorize_readonly(true, &["VIEWER".to_owned()], &rbac),
            RbacDecision::Deny(_)
        ));
        // The default READONLY name no longer restricts once reconfigured.
        assert_eq!(
            authorize_readonly(true, &["READONLY".to_owned()], &rbac),
            RbacDecision::Allow
        );
    }
}
