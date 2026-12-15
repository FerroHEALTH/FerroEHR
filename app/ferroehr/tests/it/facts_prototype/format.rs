// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facts table of design C (#7706 prototype): one fixed-width record per
//! structure node of a version, in the pre-order the node rows are numbered
//! in, built from the rendering the commit already holds, and read back by
//! plain slice access after one validation. No openEHR spec governs storage:
//! our own design.
//!
//! Layout, little-endian:
//!
//! ```text
//! header   32 B   magic "FCT1", nodes u32, strings u32, string bytes u32,
//!                 root uid string u32, template id string u32, 8 B reserved
//! nodes    56 B each (NODE)
//! strings  8 B each: offset u32, length u32, into the string bytes
//! bytes    the string bytes, each distinct string once
//! ```
//!
//! A node: `hi` (the last pre-order number of its subtree), `parent`, its
//! attribute step (string and array index), RM type, lowercased
//! `archetype_node_id`, name (raw JSON), coded name, a typed value (tag, sort
//! key, its leaf as raw JSON, its code) and its byte range in the body.

use std::borrow::Cow;
use std::collections::BTreeMap;

use ferroehr::storage::render::index::{Kind, NodeId, Rendered};
use ferroehr::storage::structure::is_structure_type;

pub(crate) const MAGIC: &[u8; 4] = b"FCT1";
pub(crate) const HEADER: usize = 32;
pub(crate) const NODE: usize = 56;
pub(crate) const NONE: u32 = u32::MAX;

/// What a node's typed value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Tag {
    None = 0,
    Number = 1,
    Text = 2,
    Coded = 3,
    Time = 4,
    Bool = 5,
}

impl Tag {
    fn of(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Self::None,
            1 => Self::Number,
            2 => Self::Text,
            3 => Self::Coded,
            4 => Self::Time,
            5 => Self::Bool,
            _ => return None,
        })
    }
}

/// One node while it is built.
#[derive(Debug, Default)]
struct Built {
    hi: u32,
    parent: u32,
    attr: u32,
    index: u16,
    rm_type: u32,
    archetype: u32,
    name: u32,
    name_code: u32,
    tag: u8,
    key: u64,
    vtext: u32,
    vcode: u32,
    start: u32,
    len: u32,
}

/// The string pool while it is built: each distinct string once.
#[derive(Debug, Default)]
struct Pool<'a> {
    ids: BTreeMap<Cow<'a, str>, u32>,
    order: Vec<Cow<'a, str>>,
}

impl<'a> Pool<'a> {
    fn id(&mut self, text: Cow<'a, str>) -> u32 {
        if let Some(id) = self.ids.get(&text) {
            return *id;
        }
        let id = u32::try_from(self.order.len()).expect("fewer than 4 G strings");
        self.ids.insert(text.clone(), id);
        self.order.push(text);
        id
    }

    fn opt(&mut self, text: Option<Cow<'a, str>>) -> u32 {
        text.map_or(NONE, |t| self.id(t))
    }
}

/// The sort key of an ISO 8601 date-time: microseconds since the epoch.
pub(crate) fn time_key(text: &str) -> Option<i64> {
    text.parse::<jiff::Timestamp>()
        .ok()
        .map(|t| i64::try_from(t.as_microsecond()).unwrap_or(i64::MAX))
}

/// Builds the facts of `body`, whose root is a versioned root.
pub(crate) fn build(body: &Rendered) -> Vec<u8> {
    let base = body.text().as_ptr() as usize;
    let mut pool = Pool::default();
    let mut nodes: Vec<Built> = Vec::with_capacity(512);
    let context_is_node = is_structure_type("EVENT_CONTEXT");
    walk(
        body,
        body.root(),
        (NONE, u16::MAX),
        NONE,
        (&mut pool, &mut nodes),
        (base, context_is_node),
    );
    let root = body.root();
    let uid = body
        .get(root, "uid")
        .and_then(|u| body.get(u, "value"))
        .map(|v| Cow::Borrowed(body.raw_text(v)));
    let template = body
        .get(root, "archetype_details")
        .and_then(|d| body.get(d, "template_id"))
        .and_then(|t| body.get(t, "value"))
        .map(|v| Cow::Borrowed(body.raw_text(v)));
    let uid = pool.opt(uid);
    let template = pool.opt(template);

    let bytes: usize = pool.order.iter().map(|s| s.len()).sum();
    let mut out = Vec::with_capacity(HEADER + nodes.len() * NODE + pool.order.len() * 8 + bytes);
    let u32_of = |n: usize| u32::try_from(n).expect("a facts table under 4 GiB");
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&u32_of(nodes.len()).to_le_bytes());
    out.extend_from_slice(&u32_of(pool.order.len()).to_le_bytes());
    out.extend_from_slice(&u32_of(bytes).to_le_bytes());
    out.extend_from_slice(&uid.to_le_bytes());
    out.extend_from_slice(&template.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    for n in &nodes {
        out.extend_from_slice(&n.hi.to_le_bytes());
        out.extend_from_slice(&n.parent.to_le_bytes());
        out.extend_from_slice(&n.attr.to_le_bytes());
        out.extend_from_slice(&n.rm_type.to_le_bytes());
        out.extend_from_slice(&n.archetype.to_le_bytes());
        out.extend_from_slice(&n.name.to_le_bytes());
        out.extend_from_slice(&n.index.to_le_bytes());
        out.push(n.tag);
        out.push(0);
        out.extend_from_slice(&n.name_code.to_le_bytes());
        out.extend_from_slice(&n.key.to_le_bytes());
        out.extend_from_slice(&n.vtext.to_le_bytes());
        out.extend_from_slice(&n.vcode.to_le_bytes());
        out.extend_from_slice(&n.start.to_le_bytes());
        out.extend_from_slice(&n.len.to_le_bytes());
    }
    let mut offset = 0u32;
    for s in &pool.order {
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&u32_of(s.len()).to_le_bytes());
        offset += u32_of(s.len());
    }
    for s in &pool.order {
        out.extend_from_slice(s.as_bytes());
    }
    out
}

/// The typed value of one node: tag, sort key, leaf raw JSON, code.
type Typed<'a> = (Tag, u64, Option<Cow<'a, str>>, Option<Cow<'a, str>>);

fn data_value<'a>(body: &'a Rendered, value: NodeId) -> Typed<'a> {
    let raw = |id: NodeId| Some(Cow::Borrowed(body.raw_text(id)));
    let none = (Tag::None, 0, None, None);
    let Some(rm) = body.rm_type(value) else {
        return none;
    };
    match rm.as_ref() {
        "DV_QUANTITY" | "DV_COUNT" => body.get(value, "magnitude").map_or(none, |m| {
            let key = body.raw_text(m).parse::<f64>().unwrap_or(f64::NAN);
            (Tag::Number, key.to_bits(), raw(m), None)
        }),
        "DV_CODED_TEXT" => body.get(value, "value").map_or(none, |v| {
            let code = body
                .get(value, "defining_code")
                .and_then(|c| body.get(c, "code_string"))
                .and_then(|c| body.str(c));
            (Tag::Coded, 0, raw(v), code)
        }),
        "DV_TEXT" => body
            .get(value, "value")
            .map_or(none, |v| (Tag::Text, 0, raw(v), None)),
        "DV_DATE_TIME" | "DV_DATE" | "DV_TIME" => body.get(value, "value").map_or(none, |v| {
            let key = body.str(v).and_then(|t| time_key(&t)).unwrap_or(i64::MIN);
            (Tag::Time, key.cast_unsigned(), raw(v), None)
        }),
        "DV_BOOLEAN" => body
            .get(value, "value")
            .map_or(none, |v| (Tag::Bool, 0, raw(v), None)),
        _ => none,
    }
}

/// The typed value a node of `rm_type` carries.
fn typed<'a>(body: &'a Rendered, node: NodeId, rm_type: &str, context_is_node: bool) -> Typed<'a> {
    let time = |member: &str| {
        body.get(node, member)
            .map_or((Tag::None, 0, None, None), |t| data_value(body, t))
    };
    match rm_type {
        "ELEMENT" => body
            .get(node, "value")
            .map_or((Tag::None, 0, None, None), |v| data_value(body, v)),
        "POINT_EVENT" | "INTERVAL_EVENT" | "ACTION" => time("time"),
        "EVENT_CONTEXT" => time("start_time"),
        "COMPOSITION" if !context_is_node => body
            .get(node, "context")
            .and_then(|c| body.get(c, "start_time"))
            .map_or((Tag::None, 0, None, None), |t| data_value(body, t)),
        _ => (Tag::None, 0, None, None),
    }
}

/// Pushes the node `node` and then, in written order, its structure children.
fn walk<'a>(
    body: &'a Rendered,
    node: NodeId,
    (attr, index): (u32, u16),
    parent: u32,
    (pool, nodes): (&mut Pool<'a>, &mut Vec<Built>),
    (base, context_is_node): (usize, bool),
) {
    let me = u32::try_from(nodes.len()).expect("fewer than 4 G nodes");
    let rm_type = body.rm_type(node).unwrap_or(Cow::Borrowed(""));
    let archetype = body
        .get_str(node, "archetype_node_id")
        .map(|a| Cow::Owned(a.to_ascii_lowercase()));
    let label = body.get(node, "name");
    let name = label
        .and_then(|n| body.get(n, "value"))
        .map(|v| Cow::Borrowed(body.raw_text(v)));
    let name_code = label
        .and_then(|n| body.get(n, "defining_code"))
        .and_then(|c| body.get(c, "code_string"))
        .and_then(|c| body.str(c));
    let (tag, key, vtext, vcode) = typed(body, node, &rm_type, context_is_node);
    let raw = body.raw(node);
    let start = u32::try_from(raw.as_ptr() as usize - base).expect("a body under 4 GiB");
    let len = u32::try_from(raw.len()).expect("a body under 4 GiB");
    let built = Built {
        hi: me,
        parent: if parent == NONE { me } else { parent },
        attr,
        index,
        rm_type: pool.id(rm_type),
        archetype: pool.opt(archetype),
        name: pool.opt(name),
        name_code: pool.opt(name_code),
        tag: tag as u8,
        key,
        vtext: pool.opt(vtext),
        vcode: pool.opt(vcode),
        start,
        len,
    };
    nodes.push(built);
    for member in body.members(node) {
        let child = Rendered::value(member);
        let structure = |id: NodeId| body.rm_type(id).is_some_and(|t| is_structure_type(&t));
        match body.kind(child) {
            Some(Kind::Object) if structure(child) => {
                let attr = pool.id(Cow::Borrowed(body.key(member)));
                walk(
                    body,
                    child,
                    (attr, u16::MAX),
                    me,
                    (pool, nodes),
                    (base, context_is_node),
                );
            }
            Some(Kind::Array) if body.items(child).first().is_some_and(|i| structure(*i)) => {
                let attr = pool.id(Cow::Borrowed(body.key(member)));
                for (i, item) in body.items(child).iter().enumerate() {
                    let i = u16::try_from(i).expect("fewer than 64 k items");
                    walk(
                        body,
                        *item,
                        (attr, i),
                        me,
                        (pool, nodes),
                        (base, context_is_node),
                    );
                }
            }
            _ => {}
        }
    }
    let hi = u32::try_from(nodes.len() - 1).expect("fewer than 4 G nodes");
    if let Some(n) = nodes.get_mut(me as usize) {
        n.hi = hi;
    }
}

/// Why a facts table is refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Invalid {
    Header,
    Length,
    Node(u32),
    String(u32),
}

/// A validated facts table, read by slice access.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Facts<'a> {
    bytes: &'a [u8],
    nodes: u32,
    strings: u32,
    table: usize,
    pool: usize,
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

#[allow(
    dead_code,
    reason = "the prototype's statements sort on the leaf; the key and code are measured in the size"
)]
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    bytes
        .get(at..at + 8)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

impl<'a> Facts<'a> {
    /// Validates `bytes` once: the header, the lengths, every node's subtree,
    /// parent, string ids and tag, and every string's range and UTF-8.
    pub(crate) fn new(bytes: &'a [u8], body_len: Option<usize>) -> Result<Self, Invalid> {
        if bytes.get(..4) != Some(MAGIC.as_slice()) || bytes.len() < HEADER {
            return Err(Invalid::Header);
        }
        let nodes = u32_at(bytes, 4);
        let strings = u32_at(bytes, 8);
        let pool_len = u32_at(bytes, 12) as usize;
        let table = HEADER + nodes as usize * NODE;
        let pool = table + strings as usize * 8;
        if nodes == 0 || pool + pool_len != bytes.len() {
            return Err(Invalid::Length);
        }
        let facts = Self {
            bytes,
            nodes,
            strings,
            table,
            pool,
        };
        for s in 0..strings {
            let at = table + s as usize * 8;
            let (off, len) = (u32_at(bytes, at) as usize, u32_at(bytes, at + 4) as usize);
            if off + len > pool_len
                || std::str::from_utf8(bytes.get(pool + off..pool + off + len).unwrap_or(&[]))
                    .is_err()
            {
                return Err(Invalid::String(s));
            }
        }
        let string_ok = |id: u32, optional: bool| (optional && id == NONE) || id < strings;
        if !string_ok(u32_at(bytes, 16), true) || !string_ok(u32_at(bytes, 20), true) {
            return Err(Invalid::Header);
        }
        for n in 0..nodes {
            let at = HEADER + n as usize * NODE;
            let field = |o: usize| u32_at(bytes, at + o);
            let hi = field(0);
            let parent = field(4);
            let ok = hi >= n
                && hi < nodes
                && (if n == 0 {
                    parent == 0
                } else {
                    parent < n && facts.hi(parent) >= hi
                })
                && string_ok(field(8), n == 0)
                && string_ok(field(12), false)
                && string_ok(field(16), true)
                && string_ok(field(20), true)
                && Tag::of(bytes.get(at + 26).copied().unwrap_or(u8::MAX)).is_some()
                && string_ok(field(28), true)
                && string_ok(field(40), true)
                && string_ok(field(44), true)
                && body_len.is_none_or(|b| field(48) as usize + field(52) as usize <= b);
            if !ok {
                return Err(Invalid::Node(n));
            }
        }
        Ok(facts)
    }

    pub(crate) fn len(self) -> u32 {
        self.nodes
    }

    fn field(self, node: u32, offset: usize) -> u32 {
        u32_at(self.bytes, HEADER + node as usize * NODE + offset)
    }

    pub(crate) fn string(self, id: u32) -> Option<&'a str> {
        if id >= self.strings {
            return None;
        }
        let at = self.table + id as usize * 8;
        let (off, len) = (
            u32_at(self.bytes, at) as usize,
            u32_at(self.bytes, at + 4) as usize,
        );
        // NOTE: validated in `new`, every string range is in bounds and UTF-8.
        std::str::from_utf8(self.bytes.get(self.pool + off..self.pool + off + len)?).ok()
    }

    pub(crate) fn hi(self, node: u32) -> u32 {
        self.field(node, 0)
    }
    pub(crate) fn parent(self, node: u32) -> u32 {
        self.field(node, 4)
    }
    pub(crate) fn attr(self, node: u32) -> u32 {
        self.field(node, 8)
    }
    pub(crate) fn rm_type(self, node: u32) -> u32 {
        self.field(node, 12)
    }
    pub(crate) fn archetype(self, node: u32) -> u32 {
        self.field(node, 16)
    }
    pub(crate) fn name(self, node: u32) -> Option<&'a str> {
        self.string(self.field(node, 20))
    }
    pub(crate) fn tag(self, node: u32) -> Tag {
        let at = HEADER + node as usize * NODE + 26;
        self.bytes
            .get(at)
            .copied()
            .and_then(Tag::of)
            .unwrap_or(Tag::None)
    }
    #[allow(
        dead_code,
        reason = "the prototype's statements sort on the leaf; the key and code are measured in the size"
    )]
    pub(crate) fn key(self, node: u32) -> u64 {
        u64_at(self.bytes, HEADER + node as usize * NODE + 32)
    }
    pub(crate) fn vtext(self, node: u32) -> Option<&'a str> {
        self.string(self.field(node, 40))
    }
    #[allow(
        dead_code,
        reason = "the prototype's statements sort on the leaf; the key and code are measured in the size"
    )]
    pub(crate) fn vcode(self, node: u32) -> Option<&'a str> {
        self.string(self.field(node, 44))
    }
    pub(crate) fn span(self, node: u32) -> std::ops::Range<usize> {
        let start = self.field(node, 48) as usize;
        start..start + self.field(node, 52) as usize
    }
    pub(crate) fn uid(self) -> Option<&'a str> {
        self.string(u32_at(self.bytes, 16))
    }
    pub(crate) fn template(self) -> Option<&'a str> {
        self.string(u32_at(self.bytes, 20))
    }

    /// The string id of `text`, `None` when this table holds no such string.
    pub(crate) fn find(self, text: &str) -> Option<u32> {
        (0..self.strings).find(|id| self.string(*id) == Some(text))
    }
}
