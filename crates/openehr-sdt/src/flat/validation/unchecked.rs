// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How the terminology of a code stands to those a constraint names, and the
//! codes that nobody can judge by the names alone.
//!
//! The texts of BASE pull two ways. `terminology_id.adoc` says of `name`:
//! "Distinct names correspond to distinct (i.e. non-compatible) terminologies".
//! `master05-identification_package.adoc` §Equivalence says that "two different
//! identifiers may also indicate the same terminology", since issuers name one
//! terminology in several ways. So a name that differs proves nothing between
//! two external terminologies: such a code is accepted and reported.

use openehr_base::v1_3::base_types::definitions::definitions_impl::LOCAL_TERMINOLOGY_ID;

use super::{ValidationKind, Validator};

/// A code of a terminology whose name differs from every one the constraint
/// names, though it may be the same terminology.
#[derive(Clone, PartialEq, Eq)]
pub struct UncheckedCode {
    /// The archetype `aqlPath` of the constrained node.
    pub path: String,
    /// The terminology the code names.
    pub terminology: String,
    /// The code.
    pub code: String,
    /// The terminologies the constraint names.
    pub named: Vec<String>,
}

impl std::fmt::Debug for UncheckedCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UncheckedCode")
            .field("path", &self.path)
            .field("named", &self.named)
            .finish_non_exhaustive()
    }
}

/// How the terminology of a code stands to those a constraint names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// It is one of them.
    Named,
    /// It can be none of them.
    Excluded,
    /// It has a name of its own, and may be one of them all the same.
    Unknown,
}

/// Whether two terminology ids name one terminology: the same name, whatever
/// its case and version.
///
/// BASE `master05-identification_package.adoc` §Equivalence: two identifiers
/// "that are the same, disregarding the version part, can usually be considered
/// as semantic equivalents".
pub(super) fn same_terminology(a: &str, b: &str) -> bool {
    fn name(id: &str) -> &str {
        id.split_once('(').map_or(id, |(name, _)| name).trim_end()
    }
    name(a).eq_ignore_ascii_case(name(b))
}

/// How the terminology `given` stands to the `named` ones.
///
/// openEHR defines `local` (BASE `openehr_definitions.adoc`) and `openehr`
/// itself, so neither is ever another terminology.
pub(super) fn standing<'n>(named: impl IntoIterator<Item = &'n str>, given: &str) -> Standing {
    let openehrs_own =
        |id: &str| same_terminology(id, LOCAL_TERMINOLOGY_ID) || same_terminology(id, "openehr");
    let mut standing = Standing::Excluded;
    for name in named {
        if same_terminology(name, given) {
            return Standing::Named;
        }
        if !openehrs_own(name) && !openehrs_own(given) {
            standing = Standing::Unknown;
        }
    }
    standing
}

impl Validator {
    /// Whether the code of `terminology` at `path` may be of one of the `named`
    /// terminologies: one that cannot be is refused, and one the names cannot
    /// judge is recorded.
    ///
    /// AOM 1.4 `c_coded_text.adoc`: `code_list` holds "codes from the
    /// terminology. No list means any code from the terminology is allowed".
    pub(super) fn is_of(
        &mut self,
        path: &str,
        named: &[String],
        (code, terminology): (&str, &str),
    ) -> bool {
        match standing(named.iter().map(String::as_str), terminology) {
            Standing::Named => true,
            Standing::Unknown => {
                self.unjudged(path, named, (code, terminology));
                false
            }
            Standing::Excluded => {
                self.push(
                    path,
                    format!(
                        "coded value '{code}' is of terminology '{terminology}', and the \
                         template constrains it to {}",
                        named.join(" or ")
                    ),
                    ValidationKind::CodedValue,
                );
                false
            }
        }
    }

    /// Records the code of `terminology` at `path`, which the `named`
    /// terminologies cannot judge.
    pub(super) fn unjudged(
        &mut self,
        path: &str,
        named: &[String],
        (code, terminology): (&str, &str),
    ) {
        let length = named.iter().map(String::len).sum::<usize>();
        if !self
            .held
            .take(path.len() + terminology.len() + code.len() + length)
        {
            return;
        }
        self.unchecked.push(UncheckedCode {
            path: path.to_owned(),
            terminology: terminology.to_owned(),
            code: code.to_owned(),
            named: named.to_vec(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Standing, standing};

    #[test]
    fn a_name_that_differs_excludes_only_where_openehr_defines_one_of_them() {
        for (named, given, expected) in [
            (&["SNOMED-CT"][..], "snomed-ct(2026-07-31)", Standing::Named),
            (&["ICD10AM(3rd_ed)"], "ICD10AM(4th_ed)", Standing::Named),
            (&["SNOMED-CT"], "SNOMED_CT", Standing::Unknown),
            (&["local", "SNOMED-CT"], "LOINC", Standing::Unknown),
            (&["SNOMED-CT"], "local", Standing::Excluded),
            (&["local", "openehr"], "LOINC", Standing::Excluded),
        ] {
            let names = named.iter().copied();
            assert_eq!(standing(names, given), expected, "{given} by {named:?}");
        }
    }
}
