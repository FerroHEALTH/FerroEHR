// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What stands above a class expression in the FROM clause: the versions it is
//! read at, and whether a `VERSION` may stand there (QUERY master03 §Containment,
//! §Version predicate).

use super::error::{AqlError, AqlFeatureError, SqlError};
use super::ir::{Link, VersionScope};

/// What a class expression stands under in the FROM clause.
#[derive(Debug, Clone)]
pub(super) struct Above<'q> {
    /// The class there.
    pub(super) class: &'q str,
    /// Its `CONTAINS` or `NOT CONTAINS`.
    pub(super) link: Link,
    /// Whether the expression is all it names, with no `AND` or `OR` beside.
    pub(super) alone: bool,
    /// The versions a VERSION at or above it selects.
    pub(super) scope: VersionScope,
}

impl Above<'_> {
    /// The versions a `class` is read at here; `named` says whether the query names
    /// its version by the `uid`.
    pub(super) fn scope_of(&self, class: &str, named: bool) -> VersionScope {
        match &self.scope {
            // NOTE: QUERY master03 §Version predicate, it selects "the versions of a versioned
            // object": what a FOLDER refers to is another one, read at its latest unless
            // the query names its version.
            VersionScope::All | VersionScope::Predicate(_) | VersionScope::OfFolder { .. }
                if self.class == "FOLDER" =>
            {
                if class == "FOLDER" {
                    VersionScope::OfFolder { named }
                } else if named {
                    VersionScope::All
                } else {
                    VersionScope::Latest
                }
            }
            scope => scope.clone(),
        }
    }

    /// Refuses the `class`, a `VERSION` or a `VERSIONED_OBJECT`, that nothing here
    /// holds; `names` says whether it states a class it contains.
    ///
    /// An EHR holds versioned objects, a `FOLDER` refers to them, and a
    /// `VERSIONED_OBJECT` has versions (RM ehr master04 §The Parts of the EHR, RM
    /// common master05 and master06 §Versioned Objects). What a version holds is
    /// content, but for the original version in the `item` of an
    /// `IMPORTED_VERSION` (RM common master06), which no path or class reaches here.
    ///
    /// # Errors
    /// [`AqlFeatureError::UnsupportedContainment`] naming both classes, and
    /// [`SqlError::Unsupported`] for a VERSION below a VERSION, and for a
    /// `VERSIONED_OBJECT` over anything but the one VERSION it contains.
    pub(super) fn holds_version(&self, class: &str, names: bool) -> Result<(), AqlError> {
        match self.class {
            "EHR" => Ok(()),
            "FOLDER" if names => Ok(()),
            "VERSIONED_OBJECT" if class == "VERSION" => {
                if self.alone && self.link == Link::Contains {
                    return Ok(());
                }
                Err(SqlError::Unsupported(
                    "a VERSIONED_OBJECT over a VERSION under NOT CONTAINS, AND or OR; \
                     name the VERSION under the EHR"
                        .to_owned(),
                )
                .into())
            }
            "VERSION" if class == "VERSION" => {
                Err(SqlError::Unsupported("VERSION CONTAINS VERSION".to_owned()).into())
            }
            above => Err(AqlFeatureError::UnsupportedContainment(
                above.to_owned(),
                class.to_owned(),
            )
            .into()),
        }
    }
}
