- The server and the viewer move to `ferrohealth-smart` 0.45.0, with
  `ferrohealth-session` 0.43.0, `ihe-iti` 0.45.0, `ferrobridge-term` 0.38.0,
  `ferrohealth-openpgp-pq` 0.2.0 on `pgp` 0.22 and `ferrohealth-ui` 0.6.12,
  so the build holds one copy of `ferrohealth-smart` and of `pgp`. The
  viewer's `[oidc]` section takes the session crate's new keys:
  `private_key` or `private_key_file` with `kid` authenticate the viewer at
  the token endpoint by `private_key_jwt`, and `[oidc.launch]` takes SMART
  App Launch 2.2.0 EHR and standalone launches of the viewer. A sign-in
  whose code the provider refuses with `invalid_grant` answers 401 with a
  fresh sign-in offered, where it answered 502.
