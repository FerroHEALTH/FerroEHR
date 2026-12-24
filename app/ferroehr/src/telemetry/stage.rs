// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stages of a request whose thread CPU the hot-path budget reads (#6321).
//!
//! With the `stage-cpu` feature each mark is a `trace` span under [`TARGET`],
//! named for its stage, which the budget's layer times with the thread's CPU
//! clock. Without it, the feature off as in every server build, [`enter`]
//! returns a value of no size and [`instrument`] returns the future it was
//! given, so a mark compiles to nothing.
//!
//! No openEHR specification governs this: our own design.

use std::future::Future;

/// The target of every stage span.
pub const TARGET: &str = "ferroehr::stage";

/// A stage of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// The authentication layer's own work outside the stages below it.
    Authentication,
    /// Verifying the credential the request presents.
    Verify,
    /// Binding the caller to its party and resolving its grants, the
    /// lookup below left out.
    Bind,
    /// The login binding's lookup of the caller's party.
    Lookup,
    /// The gates: the declared purpose, the launch context, the served
    /// methods, the patient-data gate, RBAC, SMART scopes and the patient's
    /// `PERSON`.
    Gates,
    /// The committer identity and the binding record the request carries.
    Committer,
    /// Finishing the answer: the fresh-login marks the gates add.
    Finish,
    /// The copies a ride keeps to run again: the buffered body and the
    /// request's parts.
    Copies,
    /// The task-local scopes the authentication layer runs the rest of the
    /// request in, and the ride around it, the stages inside them left out.
    Scopes,
    /// A ride's checks of the party copies: the door and the bindings
    /// confirmed before it, and whether they held once it answered.
    Ride,
    /// The stack below the authentication layer outside every other stage:
    /// routing, extractors and the handler's set-up.
    Below,
    /// The access decision: RBAC, SMART scopes, ABAC, care relationships and
    /// caseload.
    Access,
    /// Reading the request body into its typed form.
    Decode,
    /// The handler and its store calls, the stages it runs left out.
    Handler,
    /// Judging a COMPOSITION against the RM's invariants and the openEHR
    /// terminology.
    Rules,
    /// Judging a COMPOSITION against its operational template.
    Template,
    /// The facts a commit reads off a body beside its rows: its generation
    /// set, its origins, its episodes and the parties it names.
    Facts,
    /// Writing a body once as canonical JSON, indexed as it is written.
    Render,
    /// Digesting a body's content, which shares the rows of an equal tip.
    Content,
    /// Writing a version's RFC 8785 form and signing it.
    Sign,
    /// Reading the node rows off a body's rendering.
    Nodes,
    /// Compressing a body to the gzip member it is stored as.
    Compress,
    /// Laying the node rows out as the arrays their statement binds.
    Arrays,
    /// Encoding the answer.
    Encode,
    /// Building, encoding and digesting the access record and its
    /// access-log entry, the four stages below left out.
    Entry,
    /// Classifying the accessed content by the category map.
    Classify,
    /// Building the access record's access-log entry in the draft's types.
    Draft,
    /// Writing the entry's canonical form and cutting it into its stored
    /// parts and columns.
    Form,
    /// Digesting the entry's shared part and its stored facts.
    Digest,
    /// Encoding and sending the gathered access-log intake statement.
    Gather,
}

impl Stage {
    /// Every stage, in the order a request meets them.
    pub const ALL: [Self; 30] = [
        Self::Authentication,
        Self::Verify,
        Self::Bind,
        Self::Lookup,
        Self::Gates,
        Self::Committer,
        Self::Finish,
        Self::Copies,
        Self::Scopes,
        Self::Ride,
        Self::Below,
        Self::Access,
        Self::Decode,
        Self::Handler,
        Self::Rules,
        Self::Template,
        Self::Facts,
        Self::Render,
        Self::Content,
        Self::Sign,
        Self::Nodes,
        Self::Compress,
        Self::Arrays,
        Self::Encode,
        Self::Entry,
        Self::Classify,
        Self::Draft,
        Self::Form,
        Self::Digest,
        Self::Gather,
    ];

    /// The stage's name, which is also its span's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Authentication => "authentication",
            Self::Verify => "verify",
            Self::Bind => "bind",
            Self::Lookup => "lookup",
            Self::Gates => "gates",
            Self::Committer => "committer",
            Self::Finish => "finish",
            Self::Copies => "copies",
            Self::Scopes => "scopes",
            Self::Ride => "ride",
            Self::Below => "below",
            Self::Access => "access",
            Self::Decode => "decode",
            Self::Handler => "handler",
            Self::Rules => "rules",
            Self::Template => "template",
            Self::Facts => "facts",
            Self::Render => "render",
            Self::Content => "content",
            Self::Sign => "sign",
            Self::Nodes => "nodes",
            Self::Compress => "compress",
            Self::Arrays => "arrays",
            Self::Encode => "encode",
            Self::Entry => "entry",
            Self::Classify => "classify",
            Self::Draft => "draft",
            Self::Form => "form",
            Self::Digest => "digest",
            Self::Gather => "gather",
        }
    }

    /// The stage a span name names, when it names one.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|stage| stage.name() == name)
    }

    /// The stage's span.
    #[cfg(feature = "stage-cpu")]
    fn span(self) -> tracing::Span {
        match self {
            Self::Authentication => tracing::trace_span!(target: TARGET, "authentication"),
            Self::Verify => tracing::trace_span!(target: TARGET, "verify"),
            Self::Bind => tracing::trace_span!(target: TARGET, "bind"),
            Self::Lookup => tracing::trace_span!(target: TARGET, "lookup"),
            Self::Gates => tracing::trace_span!(target: TARGET, "gates"),
            Self::Committer => tracing::trace_span!(target: TARGET, "committer"),
            Self::Finish => tracing::trace_span!(target: TARGET, "finish"),
            Self::Copies => tracing::trace_span!(target: TARGET, "copies"),
            Self::Scopes => tracing::trace_span!(target: TARGET, "scopes"),
            Self::Ride => tracing::trace_span!(target: TARGET, "ride"),
            Self::Below => tracing::trace_span!(target: TARGET, "below"),
            Self::Access => tracing::trace_span!(target: TARGET, "access"),
            Self::Decode => tracing::trace_span!(target: TARGET, "decode"),
            Self::Handler => tracing::trace_span!(target: TARGET, "handler"),
            Self::Rules => tracing::trace_span!(target: TARGET, "rules"),
            Self::Template => tracing::trace_span!(target: TARGET, "template"),
            Self::Facts => tracing::trace_span!(target: TARGET, "facts"),
            Self::Render => tracing::trace_span!(target: TARGET, "render"),
            Self::Content => tracing::trace_span!(target: TARGET, "content"),
            Self::Sign => tracing::trace_span!(target: TARGET, "sign"),
            Self::Nodes => tracing::trace_span!(target: TARGET, "nodes"),
            Self::Compress => tracing::trace_span!(target: TARGET, "compress"),
            Self::Arrays => tracing::trace_span!(target: TARGET, "arrays"),
            Self::Encode => tracing::trace_span!(target: TARGET, "encode"),
            Self::Entry => tracing::trace_span!(target: TARGET, "entry"),
            Self::Classify => tracing::trace_span!(target: TARGET, "classify"),
            Self::Draft => tracing::trace_span!(target: TARGET, "draft"),
            Self::Form => tracing::trace_span!(target: TARGET, "form"),
            Self::Digest => tracing::trace_span!(target: TARGET, "digest"),
            Self::Gather => tracing::trace_span!(target: TARGET, "gather"),
        }
    }
}

/// A stage entered on the running thread until it is dropped.
#[cfg(feature = "stage-cpu")]
pub type Entered = tracing::span::EnteredSpan;

/// A stage entered on the running thread until it is dropped; nothing
/// without the `stage-cpu` feature.
#[cfg(not(feature = "stage-cpu"))]
#[derive(Debug)]
#[must_use = "the stage is left when this is dropped"]
pub struct Entered;

/// Enters `stage` on the running thread until the returned value is dropped.
///
/// Only for synchronous code: a value held across an `.await` would charge
/// the stage with whatever the thread polls meanwhile; a future takes
/// [`instrument`].
#[cfg(feature = "stage-cpu")]
#[inline]
pub fn enter(stage: Stage) -> Entered {
    stage.span().entered()
}

/// Enters `stage` on the running thread until the returned value is dropped;
/// nothing without the `stage-cpu` feature.
#[cfg(not(feature = "stage-cpu"))]
#[inline]
pub fn enter(_: Stage) -> Entered {
    Entered
}

/// `future` with `stage` entered while it is polled.
#[cfg(feature = "stage-cpu")]
#[inline]
pub fn instrument<F: Future>(stage: Stage, future: F) -> impl Future<Output = F::Output> {
    tracing::Instrument::instrument(future, stage.span())
}

/// `future` itself: without the `stage-cpu` feature a stage marks nothing.
#[cfg(not(feature = "stage-cpu"))]
#[inline]
pub fn instrument<F: Future>(_: Stage, future: F) -> F {
    future
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_is_named_once() {
        for stage in Stage::ALL {
            assert_eq!(Stage::named(stage.name()), Some(stage));
        }
        assert_eq!(Stage::named("not a stage"), None);
    }

    /// Without the feature a mark holds nothing and wraps nothing, so a server
    /// build pays for none (#6321).
    #[cfg(not(feature = "stage-cpu"))]
    #[test]
    fn a_mark_costs_nothing_without_the_feature() {
        assert_eq!(size_of::<Entered>(), 0);
        let future = std::future::ready(7_u8);
        let size = size_of_val(&future);
        let marked = instrument(Stage::Handler, future);
        assert_eq!(size_of_val(&marked), size);
        let _: std::future::Ready<u8> = marked;
    }
}
