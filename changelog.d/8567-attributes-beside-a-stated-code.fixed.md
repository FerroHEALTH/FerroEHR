- A change type and a lifecycle state keep every attribute their sender states beside the
  code and the text: `language`, `encoding`, `formatting`, `hyperlink`, `mappings` and the
  `preferred_term` of the code. They were dropped, and `mappings` were refused. An imported
  version keeps them on its lifecycle state too (#8567, #8623).
