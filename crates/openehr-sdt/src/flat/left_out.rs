// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The content of a composition its Web Template has no place for.
//!
//! The flattener follows the template's paths, so what stands beside them is
//! never visited: the filler of an open `ARCHETYPE_SLOT`, a node under a name
//! its siblings tell apart, a value of a type the template does not offer. Each
//! walk records what it reached ([`Reached`]), and [`Reached::left_out`] names
//! the rest.
//!
//! NOTE: no openEHR spec governs content without a simplified path: our own design refuses the read.

use openehr_rm::v1_2::model::is_a;

use crate::flat::instance::Instance;
use crate::flat::room::Room;

/// The objects a walk visited, by address and class: an object and its first
/// field may share an address, never a class.
///
/// The walk records them in its own order and they are read once it is done, so
/// they are a list sorted at that point.
#[derive(Debug)]
pub(crate) struct Reached<'a> {
    extents: Vec<((usize, &'a str), Extent)>,
    /// What the names in the tree are taken from.
    pub(crate) room: &'a Room,
}

/// How much of a reached object the simplified tree carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extent {
    /// The object itself; what stands below it is reached on its own.
    Node,
    /// The object with everything below it.
    Whole,
}

/// What one object of a record says about its own content.
enum Judged {
    /// The simplified tree carries it, or it is no content; whether the walk
    /// reached it.
    Settled(bool),
    /// Content the walk never reached.
    Missing,
    /// What stands below it answers; whether the walk reached the object.
    Open(bool),
}

impl<'a> Reached<'a> {
    /// Nothing reached yet, by a walk that takes the names it writes from `room`.
    pub(crate) fn within(room: &'a Room) -> Self {
        Self {
            extents: Vec::new(),
            room,
        }
    }

    /// Records that the walk emitted `rm` to `extent`.
    pub(crate) fn mark<I: Instance<'a>>(&mut self, rm: I, extent: Extent) {
        if let Some(key) = rm.identity() {
            self.extents.push((key, extent));
        }
    }

    fn extent<I: Instance<'a>>(&self, rm: I) -> Option<Extent> {
        let key = rm.identity()?;
        // The last of an object recorded twice stands.
        let after = self.extents.partition_point(|(reached, _)| *reached <= key);
        let (reached, extent) = self.extents.get(after.checked_sub(1)?)?;
        (*reached == key).then_some(*extent)
    }

    /// The RM path of each content below `rm` the walk never reached, by
    /// attribute name; an archetype no part of which was reached is one.
    pub(crate) fn left_out<I: Instance<'a>>(mut self, rm: I) -> Vec<String> {
        self.extents.sort_by_key(|(reached, _)| *reached);
        let mut out = Vec::new();
        if !self.holds_all(rm) {
            self.below(rm, &mut String::new(), &mut out);
        }
        out
    }

    /// Whether the walk reached all content below `rm`.
    fn holds_all<I: Instance<'a>>(&self, rm: I) -> bool {
        let mut all = true;
        rm.each_object(&mut |object| {
            all = all
                && match self.judge(object) {
                    Judged::Settled(_) => true,
                    Judged::Missing => false,
                    Judged::Open(_) => self.holds_all(object),
                };
        });
        all
    }

    fn judge<I: Instance<'a>>(&self, object: I) -> Judged {
        // A canonical-JSON object may leave its class to the attribute's type.
        let Some(class) = object.rm_type() else {
            return Judged::Open(false);
        };
        let extent = self.extent(object);
        if extent == Some(Extent::Whole) {
            return Judged::Settled(true);
        }
        if class == "ELEMENT" {
            // A value answers for its ELEMENT; without one, the ELEMENT does.
            let reached = match object.attr("value") {
                Some(value) => self.extent(value).is_some(),
                None => extent.is_some(),
            };
            // NOTE: RM data_structures §ELEMENT `Inv_null_flavour_indicated`: one with neither a
            // value nor a null flavour is no valid record, and it states nothing to leave out.
            let states = object.is_present("value") || object.is_present("null_flavour");
            return if states && !reached {
                Judged::Missing
            } else {
                Judged::Settled(reached)
            };
        }
        if extent.is_none() && (class == "ACTIVITY" || is_a(class, "ENTRY")) {
            return Judged::Missing;
        }
        // A `FEEDER_AUDIT` tells where the record came from and is none of its
        // content; its other details have no row in master05 §FEEDER_AUDIT.
        if !is_a(class, "PATHABLE") {
            return Judged::Settled(extent.is_some());
        }
        Judged::Open(extent.is_some())
    }

    /// Adds what is missing below `rm`, which stands at `path`, to `out`, and
    /// returns whether the walk reached anything there.
    fn below<I: Instance<'a>>(&self, rm: I, path: &mut String, out: &mut Vec<String>) -> bool {
        let mut names = rm.keys();
        names.sort_unstable();
        let (mut any, own) = (false, path.len());
        for name in names {
            let many = rm.members(name).is_some();
            for (index, object) in rm.objects(name).into_iter().enumerate() {
                path.push('/');
                path.push_str(name);
                if many {
                    path.push('[');
                    path.push_str(&(index + 1).to_string());
                    path.push(']');
                }
                any |= self.object(object, path, out);
                path.truncate(own);
            }
        }
        any
    }

    /// Adds `object` at `path`, or what is missing below it, to `out`, and
    /// returns whether the walk reached any of it.
    fn object<I: Instance<'a>>(&self, object: I, path: &mut String, out: &mut Vec<String>) -> bool {
        let reached = match self.judge(object) {
            Judged::Settled(reached) => return reached,
            Judged::Missing => {
                if self.room.take(path.len()) {
                    out.push(path.clone());
                }
                return false;
            }
            Judged::Open(reached) => reached,
        };
        let before = out.len();
        let any = self.below(object, path, out) || reached;
        if !any && out.len() > before && object.is_present("archetype_details") {
            out.truncate(before);
            out.push(path.clone());
        }
        any
    }
}
