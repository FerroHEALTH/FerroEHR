- `GET /management/flamegraph` no longer answers `503` for a window the request
  timeout cannot hold. On its own listener (`management.listen`) the management
  surface's request timeout is `server.request_timeout` raised to
  `management.profiling.max_duration` plus 10 s to render, so the full 30 s
  window is served. On the main listener the longest window is
  `server.request_timeout` less 10 s, and a longer one is refused with a `400`
  naming the timeout.
