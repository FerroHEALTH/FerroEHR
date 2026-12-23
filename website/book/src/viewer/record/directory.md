# Directory

The **Directory** tab at `/patients/{ehr_id}/directory` draws the record's
folder tree, each folder with the number of its own references. Select a
folder to list its references: each composition by name, with its template and
its commit time. A reference to anything else shows its id. **Show one folder
by path** takes the folder names from the root, such as
`/Episodes/Admission 16 Dec 2026`. The address names the selected folder by
its position in the tree, so no folder name reaches a URL.

**Directory versions** lists the versions, newest first. Open an older one to
read it, or **Restore** it: the viewer writes its folders back as a new
version, and the versions in between stay.

![The Directory tab: the folder tree, the references of one folder and the directory versions](../img/record-directory.png)

[The same page in the dark theme](../img/record-directory-dark.png)

**Edit the directory** opens the editor. Add a top folder or a subfolder,
rename a folder, or remove it with everything below it. Drag a folder to move
it, or use the menu on its handle. References move with their folder, and
removing a folder never deletes a composition. Give a reason and save: the CDR
commits one new version, and refuses it when someone saved a newer one since
you opened the editor.

![The directory editor: each folder with its name, its handle and its buttons, and the reason for the new version](../img/record-directory-edit.png)

[The same page in the dark theme](../img/record-directory-edit-dark.png)

The reads and writes are ITS-REST 1.1.0's `GET` and `PUT` on
`/ehr/{ehr_id}/directory`; the versions are FerroEHR's extension
`GET {extensions}/ehr/{ehr_id}/versioned_directory/revision_history`.
