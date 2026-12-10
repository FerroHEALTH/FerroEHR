- `openehr-adl` reads a body-less regular-form primitive whose type name is
  written in any case, such as `STRING[id9999]`, as that primitive (ADL2
  §4.3 Reference Model Type Matching, §4.5), so two of them carrying the
  primitive node id no longer raise VCOSU on a valid archetype.
