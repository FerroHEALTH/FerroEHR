// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the CDR refused of the content sent to it: the violations its problem
//! body lists for a `Prefer: return=representation` request (its extension
//! member `errors`, RFC 9457 §3.2).

use serde::Deserialize;

use crate::cdr::CdrError;

/// One violation: the RM path of the refused node and what is wrong there.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Fault {
    /// The path, that of a member of a contribution behind `versions[i]`.
    pub path: String,
    /// What the CDR says of it, which can quote a value of the record.
    pub detail: String,
}

impl std::fmt::Debug for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fault")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The member of a contribution `text` starts with and what follows it: the
/// CDR writes `versions[i]` before a path and before a message.
fn member(text: &str) -> Option<(usize, &str)> {
    let (index, rest) = text.strip_prefix("versions[")?.split_once(']')?;
    Some((index.parse().ok()?, rest.trim_start_matches('/')))
}

impl CdrError {
    /// The violations the CDR lists, none for any other refusal or failure.
    #[must_use]
    pub fn faults(&self) -> Vec<Fault> {
        #[derive(Deserialize)]
        struct Violations {
            errors: Vec<Fault>,
        }
        let Self::Status { body, .. } = self else {
            return Vec::new();
        };
        // NOTE: RFC 9457 §3.2: an extension member may be absent, and a body without one names no node.
        serde_json::from_slice::<Violations>(body.raw())
            .map_or_else(|_none| Vec::new(), |v| v.errors)
    }

    /// The version of a contribution the CDR refused, by its place in it, and
    /// the paths of the nodes it refused there; none when it could not read
    /// the version.
    #[must_use]
    pub fn refused_member(&self) -> Option<(usize, Vec<String>)> {
        let faults = self.faults();
        if let Some((index, _)) = faults.first().and_then(|fault| member(&fault.path)) {
            let of_it = faults
                .iter()
                .filter_map(|fault| member(&fault.path))
                .filter(|(at, _)| *at == index);
            return Some((index, of_it.map(|(_, path)| format!("/{path}")).collect()));
        }
        let Self::Status { body, .. } = self else {
            return None;
        };
        let (index, _) = member(body.problem()?.detail()?)?;
        Some((index, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::member;

    #[test]
    fn a_member_is_read_from_a_path_and_from_a_message() {
        assert_eq!(
            member("versions[1]//content[at0001]/data"),
            Some((1, "content[at0001]/data"))
        );
        assert_eq!(
            member("versions[0]: missing field"),
            Some((0, ": missing field"))
        );
        assert_eq!(member("versions[12]"), Some((12, "")));
        for other in ["/content[at0001]", "versions", "versions[x]/content", ""] {
            assert_eq!(member(other), None, "{other}");
        }
    }
}
