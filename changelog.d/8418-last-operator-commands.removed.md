- Five more operations of FerroEHR's own that whoever runs the server used, with
  the same checks and access-log entries as a subcommand of `ferroehr`. Each
  takes `--operator NAME`, and reads a JSON document from `--input FILE` or
  standard input, with the members the request body had (#8418):
  - `GET /admin/pmir/undone-merges` and `/undone-merges/{merge_id}`: `ferroehr
    pmir undone-merges` and `ferroehr pmir undone-merge MERGE_ID`.
  - `POST /admin/pmir/undone-merges/{merge_id}/decisions`: `ferroehr pmir decide
    MERGE_ID`, for example `echo '{"decision": "leave", "objects": ["…"],
    "reason": "theirs"}' | ferroehr pmir decide MERGE_ID --operator j.jansen`.
  - `POST /admin/ehr-access/repair`: `ferroehr ehr-access repair`.
  - `POST /admin/access-log/erase`: `ferroehr access-log erase`. The viewer's
    access log page names this command in place of its button and dialog.
- An act on the review of an undone merge names each record it read in the
  access log once, where the request named it twice.
