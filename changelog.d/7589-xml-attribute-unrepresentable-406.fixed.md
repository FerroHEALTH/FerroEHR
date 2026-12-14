- A resource whose `archetype_node_id` holds a character XML 1.0 cannot carry,
  such as U+0001, is answered `406 Not Acceptable` when asked for as XML,
  naming the character, as a text value already was. The attribute was written
  raw, so the document was not well-formed.
