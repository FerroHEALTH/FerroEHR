// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Checks each authored BMM against the class tables of its vendored
//! document: every class and attribute the document includes, and nothing
//! else, with every difference a declared [`super::Correction`].

use super::{AUTHORED, AuthoredSchema, Change, corrections};
use crate::load::bmm::{BmmClass, BmmPropKind, BmmSchema, BmmType};
use crate::plan::composition::load_bmm;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One class table, read from its `docs/UML/classes/*.adoc` file.
#[derive(Debug, Clone)]
struct Table {
    name: String,
    generics: Vec<String>,
    is_enumeration: bool,
    is_abstract: bool,
    inherit: Vec<String>,
    attributes: Vec<Attribute>,
    functions: Vec<Function>,
    literals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Attribute {
    name: String,
    mandatory: bool,
    type_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Function {
    name: String,
    parameters: usize,
    result: Option<String>,
}

fn component_docs(schema: &AuthoredSchema) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/openehr")
        .join(schema.component)
        .join("docs")
}

/// Removes the `AsciiDoc` link markup, keeping each link's text.
fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        let link = rest.find("link:");
        let xref = rest.find("<<_");
        match (link, xref) {
            (Some(l), x) if x.is_none_or(|x| l < x) => {
                let (before, after) = rest.split_at(l);
                out.push_str(before);
                let (_, text) = after.split_once('[').expect("a link carries its text");
                let (text, tail) = text.split_once(']').expect("a link text closes");
                out.push_str(text.trim_end_matches('^'));
                rest = tail;
            }
            (_, Some(x)) => {
                let (before, after) = rest.split_at(x);
                out.push_str(before);
                let (_, text) = after
                    .split_once(',')
                    .expect("a cross reference carries its text");
                let (text, tail) = text.split_once(">>").expect("a cross reference closes");
                out.push_str(text);
                rest = tail;
            }
            _ => {
                out.push_str(rest);
                break;
            }
        }
    }
    out.replace(['`', '*'], "").trim().to_owned()
}

fn parse_table(path: &Path) -> Table {
    let text = std::fs::read_to_string(path).expect("the class table reads");
    let lines: Vec<&str> = text.lines().collect();
    let mut t = Table {
        name: String::new(),
        generics: Vec::new(),
        is_enumeration: lines[0].ends_with(" Enumeration"),
        is_abstract: false,
        inherit: Vec::new(),
        attributes: Vec::new(),
        functions: Vec::new(),
        literals: Vec::new(),
    };
    let mut section = "";
    let mut i = 0;
    while i < lines.len() {
        let ln = lines[i];
        if t.name.is_empty() && ln.starts_with("2+^h|*") {
            let raw = ln.trim_start_matches("2+^h|").trim_matches('*');
            let raw = raw.strip_prefix("__").unwrap_or(raw);
            let raw = raw.strip_suffix("__").unwrap_or(raw);
            t.is_abstract = raw.contains("(abstract)");
            let raw = raw.replace("(abstract)", "");
            let raw = raw.trim();
            match raw.split_once('<') {
                Some((n, g)) => {
                    t.name = n.trim().to_owned();
                    t.generics = g
                        .trim_end_matches('>')
                        .split(',')
                        .map(|p| p.trim().to_owned())
                        .collect();
                }
                None => raw.clone_into(&mut t.name),
            }
        } else if ln.starts_with("h|*Inherit*") {
            t.inherit = clean(lines[i + 1].trim_start_matches("2+|"))
                .split(',')
                .map(|a| a.trim().to_owned())
                .collect();
        } else if let Some(s) = ["Attributes", "Functions", "Invariants", "Constants"]
            .into_iter()
            .find(|s| ln.starts_with(&format!("h|*{s}*")))
        {
            section = s;
        } else if section == "Attributes" && t.is_enumeration && ln == "h|" {
            t.literals.push(clean(lines[i + 1].trim_start_matches('|')));
        } else if matches!(section, "Attributes" | "Functions") && ln.starts_with("h|*") {
            let mut card = ln.to_owned();
            let mut j = i + 1;
            while card.matches('*').count() < 2 || !card.trim_end().ends_with('*') {
                card.push(' ');
                card.push_str(lines[j]);
                j += 1;
            }
            let mut sig = lines[j].to_owned();
            while sig.ends_with(" +") {
                j += 1;
                sig.truncate(sig.len() - 2);
                sig.push(' ');
                sig.push_str(lines[j]);
            }
            let sig = clean(sig.trim_start_matches('|'));
            let mandatory = card.contains("1..1");
            if section == "Attributes" {
                let (name, type_name) = sig.split_once(':').expect("an attribute is typed");
                t.attributes.push(Attribute {
                    name: name.trim().to_owned(),
                    mandatory,
                    type_name: type_name.replace(' ', ""),
                });
            } else {
                t.functions.push(parse_function(&sig));
            }
            i = j;
        }
        i += 1;
    }
    t
}

fn parse_function(sig: &str) -> Function {
    let sig = sig.split("__Pre__").next().unwrap_or_default().trim();
    let name_end = sig
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(sig.len());
    let (name, rest) = sig.split_at(name_end);
    let name = name.to_owned();
    let rest = rest.trim();
    let (params, result) = match rest.strip_prefix('(') {
        Some(r) => {
            let (p, after) = r.split_once(')').expect("a parameter list closes");
            let result = after.trim().strip_prefix(':').map(|t| t.replace(' ', ""));
            (p.matches(':').count(), result)
        }
        None => (0, None),
    };
    Function {
        name,
        parameters: params,
        result,
    }
}

/// The class-table files the document includes, in book order.
fn included_tables(schema: &AuthoredSchema) -> BTreeSet<String> {
    let doc = component_docs(schema).join(schema.document);
    let master = std::fs::read_to_string(doc.join("master.adoc")).expect("master.adoc reads");
    let mut out = BTreeSet::new();
    for ln in master.lines() {
        let Some(chapter) = ln
            .strip_prefix("include::master")
            .and_then(|r| r.split_once('['))
            .map(|(c, _)| format!("master{c}"))
        else {
            continue;
        };
        let text = std::fs::read_to_string(doc.join(&chapter)).expect("the chapter reads");
        for l in text.lines() {
            if let Some(rest) = l.strip_prefix("include::{uml_export_dir}/classes/") {
                out.insert(rest.split_once('[').expect("an include").0.to_owned());
            }
        }
    }
    out
}

/// `t` with every whole identifier renamed by `renames`.
fn rename_type(t: &str, renames: &BTreeMap<&str, &str>) -> String {
    let mut out = String::new();
    let mut word = String::new();
    for c in t.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            out.push_str(renames.get(word.as_str()).copied().unwrap_or(&word));
            word.clear();
            if c != ' ' {
                out.push(c);
            }
        }
    }
    out
}

fn type_text(t: &BmmType) -> String {
    match t {
        BmmType::Simple(n) => n.clone(),
        BmmType::Generic { root, params } => format!(
            "{root}<{}>",
            params.iter().map(type_text).collect::<Vec<_>>().join(",")
        ),
    }
}

fn kind_text(k: &BmmPropKind) -> String {
    match k {
        BmmPropKind::Single(t) => type_text(t),
        BmmPropKind::Container {
            container_type,
            item,
            ..
        } => format!("{container_type}<{}>", type_text(item)),
    }
}

/// The table as the authored schema should carry it, every correction applied;
/// `used` records each correction index that changed or confirmed something.
fn expected(
    table: &Table,
    schema: &AuthoredSchema,
    renames: &BTreeMap<&str, &str>,
    used: &mut BTreeSet<usize>,
) -> Table {
    let mut t = table.clone();
    t.name = rename_type(&t.name, renames);
    t.inherit = t.inherit.iter().map(|a| rename_type(a, renames)).collect();
    for a in &mut t.attributes {
        a.type_name = rename_type(&a.type_name, renames);
    }
    for f in &mut t.functions {
        f.result = f.result.as_deref().map(|r| rename_type(r, renames));
    }
    for (i, c) in corrections(schema).iter().enumerate() {
        let hit = match &c.change {
            Change::RenameClass { from, .. } => table.name == *from,
            Change::RenameAttribute { class, from, to } if table.name == *class => {
                t.attributes
                    .iter_mut()
                    .filter(|a| a.name == *from)
                    .map(|a| a.name = (*to).to_owned())
                    .count()
                    == 1
            }
            Change::DropAttribute { class, attribute } if table.name == *class => {
                let before = t.attributes.len();
                t.attributes.retain(|a| a.name != *attribute);
                t.attributes.len() + 1 == before
            }
            Change::RenameGenericParameter { class, from, to } if table.name == *class => {
                t.generics
                    .iter_mut()
                    .filter(|g| *g == from)
                    .map(|g| *g = (*to).to_owned())
                    .count()
                    == 1
            }
            Change::DropFunction { class, function } if table.name == *class => {
                let before = t.functions.len();
                t.functions.retain(|f| f.name != *function);
                t.functions.len() + 1 == before
            }
            Change::RenameFunction { class, from, to } if table.name == *class => {
                t.functions
                    .iter_mut()
                    .filter(|f| f.name == *from)
                    .map(|f| f.name = (*to).to_owned())
                    .count()
                    == 1
            }
            Change::RetypeResult {
                class,
                function,
                from,
                to,
            } if table.name == *class => {
                t.functions
                    .iter_mut()
                    .filter(|f| f.name == *function && f.result.as_deref() == Some(from))
                    .map(|f| f.result = Some((*to).to_owned()))
                    .count()
                    == 1
            }
            Change::KeepAttribute {
                class,
                attribute,
                type_name,
            } if table.name == *class => table
                .attributes
                .iter()
                .any(|a| a.name == *attribute && a.type_name == *type_name),
            Change::KeepClass { class, attributes } if table.name == *class => {
                table.attributes.len() == *attributes
            }
            Change::KeepLiterals { class, literals } if table.name == *class => {
                table.literals == *literals
            }
            _ => false,
        };
        if hit {
            used.insert(i);
        }
    }
    t
}

fn compare(want: &Table, got: &BmmClass, bounds: &BTreeMap<(&str, &str), &str>) -> Vec<String> {
    let mut diffs = Vec::new();
    let n = &want.name;
    if want.is_enumeration {
        let literals = got
            .enumeration
            .as_ref()
            .map(|e| e.item_names.clone())
            .unwrap_or_default();
        if literals != want.literals {
            diffs.push(format!(
                "{n}: literals {literals:?}, table {:?}",
                want.literals
            ));
        }
        return diffs;
    }
    if got.is_abstract != want.is_abstract {
        diffs.push(format!("{n}: abstract {}", got.is_abstract));
    }
    let inherit: Vec<String> = want
        .inherit
        .iter()
        .filter(|a| !a.is_empty())
        .cloned()
        .collect();
    if got.ancestors != inherit {
        diffs.push(format!(
            "{n}: ancestors {:?}, table {inherit:?}",
            got.ancestors
        ));
    }
    let generics: Vec<String> = got.generic_params.iter().map(|g| g.name.clone()).collect();
    if generics != want.generics {
        diffs.push(format!(
            "{n}: generics {generics:?}, table {:?}",
            want.generics
        ));
    }
    for g in &got.generic_params {
        let declared = bounds.get(&(n.as_str(), g.name.as_str())).copied();
        if g.conforms_to.as_deref() != declared {
            diffs.push(format!(
                "{n}<{}>: bound {:?}, declared {declared:?}",
                g.name, g.conforms_to
            ));
        }
    }
    let attributes: Vec<Attribute> = got
        .properties
        .iter()
        .map(|p| Attribute {
            name: p.name.clone(),
            mandatory: p.is_mandatory,
            type_name: kind_text(&p.kind),
        })
        .collect();
    if attributes != want.attributes {
        diffs.push(format!(
            "{n}: attributes {attributes:?}, table {:?}",
            want.attributes
        ));
    }
    let functions: Vec<Function> = got
        .functions
        .iter()
        .map(|f| Function {
            name: f.name.clone(),
            parameters: f.parameter_count,
            result: f.result.as_ref().map(kind_text),
        })
        .collect();
    if functions != want.functions {
        diffs.push(format!(
            "{n}: functions {functions:?}, table {:?}",
            want.functions
        ));
    }
    diffs
}

/// The table an [`Change::AddClass`] declares.
fn added_table(
    class: &str,
    ancestors: &[&str],
    attributes: &[(&'static str, bool, &'static str)],
) -> Table {
    Table {
        name: class.to_owned(),
        generics: Vec::new(),
        is_enumeration: false,
        is_abstract: false,
        inherit: ancestors.iter().map(|a| (*a).to_owned()).collect(),
        attributes: attributes
            .iter()
            .map(|(name, mandatory, type_name)| Attribute {
                name: (*name).to_owned(),
                mandatory: *mandatory,
                type_name: (*type_name).to_owned(),
            })
            .collect(),
        functions: Vec::new(),
        literals: Vec::new(),
    }
}

/// Every difference between `schema`'s BMM and its class tables that no
/// correction declares, and every correction that matched nothing.
fn check(schema: &AuthoredSchema) -> Vec<String> {
    let bmm: BmmSchema = load_bmm(schema.file).expect("the authored BMM loads");
    check_bmm(schema, &bmm)
}

fn check_bmm(schema: &AuthoredSchema, bmm: &BmmSchema) -> Vec<String> {
    let all = corrections(schema);
    let renames: BTreeMap<&str, &str> = all
        .iter()
        .filter_map(|c| match c.change {
            Change::RenameClass { from, to } => Some((from, to)),
            _ => None,
        })
        .collect();
    let bounds: BTreeMap<(&str, &str), &str> = all
        .iter()
        .filter_map(|c| match c.change {
            Change::Bound {
                class,
                parameter,
                bound,
            } => Some(((class, parameter), bound)),
            _ => None,
        })
        .collect();
    let mut files = included_tables(schema);
    let mut used = BTreeSet::new();
    let mut added = Vec::new();
    for (i, c) in all.iter().enumerate() {
        match c.change {
            Change::AddClass {
                class,
                ancestors,
                attributes,
            } => {
                added.push((added_table(class, ancestors, attributes), c.errata));
                used.insert(i);
            }
            Change::ExportTable { class } => {
                files.insert(format!("{}.adoc", class.to_lowercase()));
                used.insert(i);
            }
            Change::Bound { class, .. } if bmm.classes.contains_key(class) => {
                used.insert(i);
            }
            _ => {}
        }
    }
    let classes = component_docs(schema).join("UML/classes");
    let mut diffs = Vec::new();
    let mut expected_names = BTreeSet::new();
    for f in &files {
        let table = parse_table(&classes.join(f));
        let want = expected(&table, schema, &renames, &mut used);
        expected_names.insert(want.name.clone());
        match bmm.classes.get(&want.name) {
            Some(got) => diffs.extend(compare(&want, got, &bounds)),
            None => diffs.push(format!("{}: in the tables, not in the BMM", want.name)),
        }
    }
    for (want, errata) in &added {
        expected_names.insert(want.name.clone());
        let Some(got) = bmm.classes.get(&want.name) else {
            diffs.push(format!("{}: declared added, not in the BMM", want.name));
            continue;
        };
        diffs.extend(compare(want, got, &bounds));
        let reference = errata.and_then(|e| e.strip_prefix("FerroTASK "));
        let doc = got.documentation.as_deref().unwrap_or_default();
        if !reference.is_some_and(|r| doc.contains(r)) {
            diffs.push(format!("{}: documentation names no erratum", want.name));
        }
    }
    for (name, class) in &bmm.classes {
        if !expected_names.contains(name) {
            diffs.push(format!("{name}: in the BMM, not in the tables"));
        }
        let doc = class.documentation.as_deref().unwrap_or_default();
        if !doc.contains("class table `docs/UML/classes/") {
            diffs.push(format!("{name}: documentation is not a section reference"));
        }
        for p in &class.properties {
            let doc = p.documentation.as_deref().unwrap_or_default();
            if !doc.starts_with(&format!("`{name}.{}`, ", p.name)) {
                diffs.push(format!(
                    "{name}.{}: documentation is not a reference",
                    p.name
                ));
            }
        }
    }
    for (i, _) in all.iter().enumerate() {
        if !used.contains(&i) {
            diffs.push(format!("correction {i} of {} matches nothing", schema.file));
        }
    }
    diffs
}

#[test]
fn each_authored_bmm_matches_its_class_tables_but_for_the_declared_corrections() {
    for schema in &AUTHORED {
        let diffs = check(schema);
        assert!(diffs.is_empty(), "{}:\n{}", schema.file, diffs.join("\n"));
    }
}

#[test]
fn every_correction_has_a_ground_and_each_erratum_reference_is_a_ferrotask_erratum_id() {
    for schema in &AUTHORED {
        for c in corrections(schema) {
            assert_ne!(c.ground, "");
            if let Some(e) = c.errata {
                let ids = e.strip_prefix("FerroTASK ").unwrap_or_default();
                let erratum = |id: &str| {
                    let mut parts = id.split('-');
                    parts.next() == Some("ERR")
                        && parts.next().is_some_and(|s| {
                            s.starts_with(|ch: char| ch.is_ascii_uppercase())
                                && s.chars()
                                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
                        })
                        && parts.next().is_some_and(|n| {
                            n.len() == 3 && n.chars().all(|ch| ch.is_ascii_digit())
                        })
                        && parts.next().is_none()
                };
                assert!(!ids.is_empty() && ids.split(", ").all(erratum), "{e}");
            }
        }
    }
}

#[test]
fn the_reader_sees_the_task_plan_table() {
    let schema = &AUTHORED[0];
    let t = parse_table(&component_docs(schema).join("UML/classes/task_plan.adoc"));
    assert_eq!(t.name, "TASK_PLAN");
    assert_eq!(t.inherit, ["CONTENT_ITEM"]);
    assert_eq!(t.attributes.len(), 12);
    assert_eq!(
        t.attributes
            .iter()
            .find(|a| a.name == "indications")
            .map(|a| a.type_name.as_str()),
        Some("List<DV_TEXT>")
    );
}

#[test]
fn an_undeclared_difference_is_reported() {
    let schema = &AUTHORED[1];
    let mut bmm = load_bmm(schema.file).expect("the CDS BMM loads");
    let rule = bmm.classes.get_mut("RULE").expect("RULE");
    rule.properties.retain(|p| p.name != "priority");
    let table = parse_table(&component_docs(schema).join("UML/classes/rule.adoc"));
    let mut used = BTreeSet::new();
    let want = expected(&table, schema, &BTreeMap::new(), &mut used);
    let diffs = compare(
        &want,
        bmm.classes.get("RULE").expect("RULE"),
        &BTreeMap::new(),
    );
    assert_eq!(diffs.len(), 1, "{diffs:?}");
}

#[test]
fn an_added_class_is_checked_against_its_declaration() {
    let schema = &AUTHORED[1];
    let mut bmm = load_bmm(schema.file).expect("the CDS BMM loads");
    let diffs = check_bmm(schema, &bmm);
    assert_eq!(diffs, Vec::<String>::new());
    let real = bmm.classes.get_mut("REAL_CONSTANT").expect("REAL_CONSTANT");
    real.properties
        .iter_mut()
        .find(|p| p.name == "value")
        .expect("REAL_CONSTANT.value")
        .kind = BmmPropKind::Single(BmmType::Simple("Real".to_owned()));
    let diffs = check_bmm(schema, &bmm);
    assert_eq!(diffs.len(), 1, "{diffs:?}");
    bmm.classes.remove("REAL_CONSTANT");
    let diffs = check_bmm(schema, &bmm);
    assert_eq!(
        diffs,
        ["REAL_CONSTANT: declared added, not in the BMM"],
        "{diffs:?}"
    );
}
