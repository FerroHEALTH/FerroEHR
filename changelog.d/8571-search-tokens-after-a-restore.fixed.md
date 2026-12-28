- A server that kept running while its database was restored no longer files
  audit records under search tokens it remembered from before the restore. It
  notices the restored database at its first write and looks the tokens up
  again. The book now says to stop every server before a restore, and what to
  do about records a release candidate filed wrongly.
