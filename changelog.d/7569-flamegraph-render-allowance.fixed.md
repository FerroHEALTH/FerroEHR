- `GET /management/flamegraph` allows 20 s past its sample window to resolve
  and render the frames, where it allowed 10 s: with the image's debug file
  mounted, resolving a 12 s window took 10 to 12 s under load, so the full 30 s
  window on management's own listener answered `503`. That listener's request
  timeout is now `management.profiling.max_duration` plus 20 s, and on the main
  listener the longest window is `server.request_timeout` less 20 s, 10 s with
  the default timeout.
