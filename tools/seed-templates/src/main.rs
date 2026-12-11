// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Writes the operational templates FerroEHR authors for the sandbox seed,
//! from the CKM archetypes the corpus vendors (#7511).
//!
//! Each template is a [`TemplateDefinition`] over AM 1.4 archetypes, which
//! `openehr_its::opt14_writer` flattens into an OPT 1.4, as the template
//! flattener of `AM/docs/Overview/master05-artefacts.adoc` §Artefacts does.
//! The committed file is the writer's output, so a change to a template is a
//! change to its definition here.
//!
//! # Examples
//!
//! ```text
//! seed-templates           # write every template
//! seed-templates --check   # fail when a committed template differs
//! ```

mod death;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use openehr_its::opt14::types::Archetype;
use openehr_its::opt14_writer::{ArchetypeLibrary, TemplateDefinition};

/// Where the vendored CKM archetypes are, as AM 1.4 XML.
const ARCHETYPES: &str = "corpus/archetypes/ckm/xml";

/// Where the written templates go.
const TEMPLATES: &str = "scripts/sandbox/seed/templates";

/// One template the seed loads: its file name, its definition and the
/// archetypes the definition names.
struct Template {
    file: &'static str,
    definition: TemplateDefinition,
    archetypes: &'static [&'static str],
}

/// Every template this tool writes.
fn templates() -> Vec<Template> {
    vec![Template {
        file: death::FILE,
        definition: death::definition(),
        archetypes: &death::ARCHETYPES,
    }]
}

/// The repository root, two levels above this crate.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The archetypes `ids`, read from the vendored XML.
fn library(root: &Path, ids: &[&str]) -> Result<ArchetypeLibrary> {
    let mut library = ArchetypeLibrary::default();
    for id in ids {
        let path = root.join(ARCHETYPES).join(format!("{id}.xml"));
        let xml = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let archetype = openehr_its::xml::runtime::from_xml::<Archetype>(&xml)
            .with_context(|| format!("parsing {}", path.display()))?;
        library.insert(archetype);
    }
    Ok(library)
}

/// The OPT `template` writes.
fn written(root: &Path, template: &Template) -> Result<String> {
    let library = library(root, template.archetypes)?;
    openehr_its::opt14_writer::write(&template.definition, &library)
        .with_context(|| format!("writing {}", template.file))
}

fn main() -> Result<()> {
    let check = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--check") => true,
        Some(_) => bail!("usage: seed-templates [--check]"),
    };
    let root = root();
    let mut out = io::stdout().lock();
    for template in templates() {
        let path = root.join(TEMPLATES).join(template.file);
        let opt = written(&root, &template)?;
        if check {
            let committed = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            if committed != opt {
                bail!(
                    "{TEMPLATES}/{} differs from its definition: run cargo run -p seed-templates",
                    template.file
                );
            }
            writeln!(out, "{} matches its definition", template.file)?;
        } else {
            std::fs::write(&path, opt).with_context(|| format!("writing {}", path.display()))?;
            writeln!(out, "wrote {TEMPLATES}/{}", template.file)?;
        }
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TEMPLATES, root, templates, written};

    /// Every committed template is what its definition writes, byte for
    /// byte.
    #[test]
    fn every_committed_template_is_its_definitions_output() {
        let root = root();
        for template in templates() {
            let path = root.join(TEMPLATES).join(template.file);
            let committed = std::fs::read_to_string(&path).expect("the committed template reads");
            let opt = written(&root, &template).expect("the definition writes");
            assert!(
                committed == opt,
                "{} differs from its definition: run cargo run -p seed-templates",
                path.display()
            );
        }
    }

    /// The writer is deterministic: the same definition writes the same
    /// bytes twice.
    #[test]
    fn a_definition_writes_the_same_bytes_twice() {
        let root = root();
        for template in templates() {
            assert_eq!(
                written(&root, &template).expect("writes"),
                written(&root, &template).expect("writes again"),
            );
        }
    }
}
