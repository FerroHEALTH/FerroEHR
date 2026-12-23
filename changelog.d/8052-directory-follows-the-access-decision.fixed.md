- A directory follows the access decision, as every other read does: it names
  only the objects its reader may read, on every route that serves a folder
  and in AQL. An update never removes a reference its writer may not read.
  A folder version whose reader may not read everything it names is served
  without its signature. No setting changes and nothing needs to be migrated.
