- A change type and a lifecycle state keep every attribute their sender states beside the
  code and the text: `language`, `encoding`, `formatting`, `hyperlink`, `mappings`, the
  `preferred_term` of the code, and the release in a terminology id such as
  `openehr(3.1.0)`, which AQL answers too. They were dropped, and `mappings` were refused.
  An imported version keeps them on its lifecycle state too (#8567, #8623).
