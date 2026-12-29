- A request with the character `U+0000` in its address or in a text of its body is
  refused with a `400` that names the character. PostgreSQL stores it in no text,
  so such a commit was answered `500`.
