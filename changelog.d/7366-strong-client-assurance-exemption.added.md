- `[[authz.strong_clients]]` lists the system clients that authenticate by
  strong client authentication (`private_key_jwt`, or mutual TLS) and read
  patient data under the `[authz.assurance] minimum`, which concerns natural
  persons (EHDS Annex II 3.1). A client-credentials token of a listed issuer
  and `client_id`, bound to the TLS client certificate where the table sets
  `certificate_bound`, passes the minimum, and its access record names the
  exemption in `assurance_value`. None is listed by default, and every other
  caller below the minimum is refused as before. A certificate-bound access
  token (RFC 8705 §3) is now held to the client certificate of the mutual-TLS
  connection the request arrived on.
