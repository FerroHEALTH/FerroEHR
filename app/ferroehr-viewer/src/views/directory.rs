// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's directory as its pages draw it, and the `FOLDER` tree an edit
//! of it makes.
//!
//! A folder is named by its position in the tree (`0.1`, the root empty), so
//! no folder name reaches an address. An edit posts the folders below the
//! root in document order, each with its depth and the position it had in the
//! version it was drawn from; what the page does not draw (references,
//! details, archetype, links) comes from that version. No specification
//! governs the shape: our own design.

use std::collections::BTreeMap;
use std::fmt;

use openehr_base::v1_3::base_types::identification::object_ref::ObjectRef;
use openehr_rm::v1_2::common::directory::folder::Folder;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use serde::Serialize;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::directory::Referred;
use crate::cdr::lifecycle::Draft;
use crate::views::composition::text;
use crate::views::tags::object_of;

/// The node id of a folder the viewer adds below the root.
const NODE: &str = "at0001";

/// One reference of a folder.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    /// The versioned object it refers to.
    pub object: Option<Uuid>,
    /// The latest version of the composition, `None` for a reference to
    /// anything the record's compositions do not hold.
    pub version: Option<String>,
    /// Whether that version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// The composition's name.
    pub name: Option<String>,
    /// The composition's template.
    pub template: Option<String>,
    /// When the composition was committed.
    pub committed: Option<String>,
}

impl fmt::Debug for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reference")
            .field("object", &self.object)
            .finish_non_exhaustive()
    }
}

impl Reference {
    /// The reference `item`, named from `compositions`.
    fn of(item: &ObjectRef, compositions: &BTreeMap<Uuid, Referred>) -> Self {
        let object = object_of(item);
        let composition = object.and_then(|object| compositions.get(&object));
        Self {
            object,
            version: composition.map(|found| found.version.clone()),
            draft: composition.and_then(|found| found.draft),
            name: composition.map(|found| found.name.clone()),
            template: composition.and_then(|found| found.template.clone()),
            committed: composition.and_then(|found| found.committed.clone()),
        }
    }
}

/// One folder of the tree, in document order.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRow {
    /// Its position: the index at each level, joined by a dot.
    pub key: String,
    /// Its name.
    pub name: String,
    /// Its depth, the root at zero.
    pub depth: usize,
    /// Its own references.
    pub references: Vec<Reference>,
}

impl fmt::Debug for FolderRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderRow")
            .field("key", &self.key)
            .field("references", &self.references.len())
            .finish_non_exhaustive()
    }
}

/// A version of the directory as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Directory {
    /// The version id, which a save names as the version it replaces.
    pub version: Option<String>,
    /// The version's trunk number.
    pub number: Option<u32>,
    /// The folders in document order, the root first.
    pub folders: Vec<FolderRow>,
}

/// Adds the row of `folder` at `key` and those below it to `rows`.
fn walk(
    folder: &Folder,
    key: &str,
    depth: usize,
    compositions: &BTreeMap<Uuid, Referred>,
    rows: &mut Vec<FolderRow>,
) {
    rows.push(FolderRow {
        key: key.to_owned(),
        name: text(&folder.name).to_owned(),
        depth,
        references: folder
            .items
            .iter()
            .flatten()
            .map(|item| Reference::of(item, compositions))
            .collect(),
    });
    for (index, child) in folder.folders.iter().flatten().enumerate() {
        let below = if key.is_empty() {
            index.to_string()
        } else {
            format!("{key}.{index}")
        };
        walk(child, &below, depth + 1, compositions, rows);
    }
}

impl Directory {
    /// The page's view of `root`, its references named from `compositions`.
    #[must_use]
    pub fn of(root: &Folder, compositions: &BTreeMap<Uuid, Referred>) -> Self {
        let version = root.uid.as_ref().map(|uid| uid.value().to_owned());
        let mut folders = Vec::new();
        walk(root, "", 0, compositions, &mut folders);
        Self {
            number: version
                .as_deref()
                .and_then(|uid| uid.parse::<VersionUid>().ok())
                .and_then(|uid| uid.number()),
            version,
            folders,
        }
    }
}

/// One folder of an edit, in document order below the root.
#[laravel::input]
#[derive(Clone, PartialEq, Eq)]
#[validate(anyone)]
pub struct EditedFolder {
    /// Its position in the version the editor opened, `None` for a new one.
    pub key: Option<String>,
    /// Its name.
    #[validate(required.message("unnamed"))]
    pub name: String,
    /// Its depth, a folder below the root at one.
    pub depth: usize,
}

impl fmt::Debug for EditedFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EditedFolder")
            .field("key", &self.key)
            .field("depth", &self.depth)
            .finish_non_exhaustive()
    }
}

/// Why an edit makes no tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EditError {
    /// A folder has no name (RM 1.2.0, `LOCATABLE.name` is `1..1`).
    #[error("a folder of the edit has no name")]
    Unnamed,
    /// A position that the opened version does not hold or that comes twice,
    /// or a depth that skips a level.
    #[error("the edit does not fit the version it was opened from")]
    Unfit,
}

/// A plain text of `value`.
fn plain(value: &str) -> DvText {
    DvText::DvText(DvTextData {
        value: value.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    })
}

/// Takes the folders below `folder` apart into `parts` by position, each
/// without its own subfolders.
fn take_apart(folder: &mut Folder, key: &str, parts: &mut BTreeMap<String, Folder>) {
    for (index, mut child) in folder.folders.take().into_iter().flatten().enumerate() {
        let below = if key.is_empty() {
            index.to_string()
        } else {
            format!("{key}.{index}")
        };
        take_apart(&mut child, &below, parts);
        parts.insert(below, child);
    }
}

/// Puts the innermost open folder of `open` into the one that holds it.
fn close(open: &mut Vec<Folder>, root: &mut Folder) {
    if let Some(done) = open.pop() {
        open.last_mut()
            .unwrap_or(root)
            .folders
            .get_or_insert_default()
            .push(done);
    }
}

/// The directory `edits` makes of the version `root`: a folder that keeps its
/// position keeps everything but its name and place, and a folder no edit
/// names is gone with its references.
///
/// # Errors
/// Returns [`EditError`] for a folder without a name, a position `root` does
/// not hold or an edit names twice, and a depth that skips a level.
pub fn edited(mut root: Folder, edits: &[EditedFolder]) -> Result<Folder, EditError> {
    let mut parts = BTreeMap::new();
    take_apart(&mut root, "", &mut parts);
    let mut open: Vec<Folder> = Vec::new();
    for edit in edits {
        let name = edit.name.trim();
        if name.is_empty() {
            return Err(EditError::Unnamed);
        }
        if edit.depth == 0 || edit.depth > open.len() + 1 {
            return Err(EditError::Unfit);
        }
        while open.len() >= edit.depth {
            close(&mut open, &mut root);
        }
        let folder = match &edit.key {
            Some(key) => {
                let mut kept = parts.remove(key).ok_or(EditError::Unfit)?;
                if text(&kept.name) != name {
                    kept.name = plain(name);
                }
                kept
            }
            None => Folder {
                name: plain(name),
                archetype_node_id: NODE.to_owned(),
                uid: None,
                links: None,
                archetype_details: None,
                feeder_audit: None,
                items: None,
                folders: None,
                details: None,
            },
        };
        open.push(folder);
    }
    while !open.is_empty() {
        close(&mut open, &mut root);
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use openehr_rm::v1_2::common::directory::folder::Folder;

    use super::{Directory, EditError, EditedFolder, edited};
    use crate::cdr::directory::Referred;

    /// The invented directory: two folders, the first with a subfolder that
    /// holds a reference.
    fn directory() -> Folder {
        serde_json::from_str(include_str!("../../tests/fixtures/cdr/directory.json"))
            .expect("a FOLDER")
    }

    fn edit(key: Option<&str>, name: &str, depth: usize) -> EditedFolder {
        EditedFolder {
            key: key.map(str::to_owned),
            name: name.to_owned(),
            depth,
        }
    }

    /// The drawn tree of `folder`: each folder's name, depth and references.
    fn drawn(folder: &Folder) -> Vec<(String, usize, usize)> {
        Directory::of(folder, &BTreeMap::new())
            .folders
            .into_iter()
            .map(|row| (row.name, row.depth, row.references.len()))
            .collect()
    }

    fn row(name: &str, depth: usize, references: usize) -> (String, usize, usize) {
        (name.to_owned(), depth, references)
    }

    #[test]
    fn a_directory_is_drawn_in_document_order_by_position() {
        let view = Directory::of(&directory(), &BTreeMap::new());
        let keys: Vec<_> = view.folders.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["", "0", "0.0", "0.1", "1"]);
        assert_eq!(view.number, Some(3));
    }

    #[test]
    fn a_reference_is_named_by_the_composition_it_refers_to() {
        let object = "c1a4e0d2-7b35-4f86-9d10-2e5f8a6b3c01"
            .parse()
            .expect("a uuid");
        let compositions = BTreeMap::from([(
            object,
            Referred {
                version: format!("{object}::example.cdr::2"),
                draft: None,
                name: String::from("Admission note"),
                template: Some(String::from("example.admission.v2")),
                committed: None,
            },
        )]);
        let view = Directory::of(&directory(), &compositions);
        let references: Vec<_> = view
            .folders
            .iter()
            .flat_map(|folder| &folder.references)
            .map(|reference| reference.name.as_deref())
            .collect();
        assert_eq!(references, [Some("Admission note"), None, None, None]);
    }

    #[test]
    fn a_moved_and_renamed_folder_keeps_its_references() {
        let tree = edited(
            directory(),
            &[
                edit(Some("0"), "Episodes", 1),
                edit(Some("1"), "Letters", 1),
                edit(Some("0.0"), "Admission", 2),
                edit(None, "Research consent", 1),
            ],
        )
        .expect("a tree");
        assert_eq!(
            drawn(&tree),
            [
                row("root", 0, 0),
                row("Episodes", 1, 0),
                row("Letters", 1, 1),
                row("Admission", 2, 2),
                row("Research consent", 1, 0),
            ]
        );
    }

    #[test]
    fn an_edit_that_changes_nothing_makes_the_same_directory() {
        let edits: Vec<_> = Directory::of(&directory(), &BTreeMap::new())
            .folders
            .iter()
            .skip(1)
            .map(|row| edit(Some(&row.key), &row.name, row.depth))
            .collect();
        assert_eq!(edited(directory(), &edits), Ok(directory()));
    }

    #[test]
    fn an_edit_without_folders_leaves_the_root_alone() {
        let tree = edited(directory(), &[]).expect("a tree");
        assert_eq!(tree.folders, None);
    }

    #[test]
    fn an_edit_that_does_not_fit_is_refused() {
        for edits in [
            vec![edit(Some("7"), "Nowhere", 1)],
            vec![edit(Some("0"), "Once", 1), edit(Some("0"), "Twice", 1)],
            vec![edit(None, "Too deep", 2)],
            vec![edit(None, "The root's place", 0)],
        ] {
            assert_eq!(edited(directory(), &edits), Err(EditError::Unfit));
        }
        assert_eq!(
            edited(directory(), &[edit(Some("0"), "  ", 1)]),
            Err(EditError::Unnamed)
        );
    }
}
