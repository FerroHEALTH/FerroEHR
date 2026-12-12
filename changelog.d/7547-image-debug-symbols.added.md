- Each image build keeps the stripped server binary's symbols and line tables
  in a separate debug file, which the binary names in its `.gnu_debuglink`
  section. A release attaches `ferroehr-<tag>-image-amd64.debug` and
  `ferroehr-<tag>-image-arm64.debug`, a `main` image keeps its pair as Containers
  run artifacts for 90 days, and `docker build --target debug-symbols` writes the
  file of a from-source build. Mounted read-only at
  `/usr/lib/debug/usr/local/bin/ferroehr.debug`, it lets
  `GET /management/flamegraph` of the published image resolve to functions and
  `file:line`. The image stays stripped.
