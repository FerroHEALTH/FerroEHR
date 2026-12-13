- The clinical schema stores each version's canonical body as one gzip
  member (migration `clinical/0017`), and no statement parses the body: the
  commit guard reads a composition's category off its root node row. A read
  moves the compressed bytes from PostgreSQL and inflates them; every format
  the REST API serves is unchanged. The migration rewrites the stored bodies
  in place, and the party schema keeps its bodies as text.
