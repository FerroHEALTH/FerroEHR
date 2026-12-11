#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Assemble the full Pages site tree into ./_site, exactly as CI does — so
# "works on my machine" == the deployed layout (URL scheme, frozen versions,
# and workflow all match the Docs CI job).
#
#   --dev-only   landing + /docs/dev/ + versions.json + 404 + robots
#                (the PR/build-job path — no frozen versions, no deploy)
#   --full       everything above PLUS the frozen /docs/vX.Y.Z/ trees from the
#                docs-dist branch (a superseded patch as redirects to the
#                newest patch of its minor), /docs/latest/ copied from the
#                newest frozen release, and a generated sitemap.xml (the
#                deploy path)
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"
OUT="$ROOT/_site"
# The site is served from the ferroehr.eu apex (GitHub Pages custom domain),
# so it lives at the domain ROOT: SITE_BASE is empty. Both stay overridable so
# a sub-path build (e.g. a fork's project-pages URL) is still one env var away.
SITE_ORIGIN="${SITE_ORIGIN:-https://ferroehr.eu}"
SITE_BASE="${SITE_BASE:-}"
MODE="${1:---dev-only}"

log() { printf '\033[1;33m[build-site]\033[0m %s\n' "$*"; }

build_book() {
  # The site URL carries its trailing slash; the destination is absolute.
  local site_url="$1" dest="$2"
  log "book -> $dest  (site-url $site_url)"
  MDBOOK_OUTPUT__HTML__SITE_URL="$site_url" mdbook build "$ROOT/website/book" -d "$dest" >/dev/null
  # The dev book documents the version the workspace carries.
  bash "$ROOT/scripts/site/version-markers.sh" "$dest" "$(workspace_version)"
}

# The [workspace.package] version of the root Cargo.toml.
workspace_version() {
  awk '/^\[workspace\.package\]/ { p = 1; next } /^\[/ { p = 0 }
    p && $1 == "version" { if (match($0, /"[^"]*"/)) { print substr($0, RSTART + 1, RLENGTH - 2); exit } }' "$ROOT/Cargo.toml"
}

# 1. Conformance claims are derived from the committed runner artifacts. The
#    book include is generated before mdbook runs, and the landing's data-cnf
#    markers are filled after the copy (step 3). Sources carry no numbers
#    (CI: scripts/checks/conformance-numbers.sh).
bash "$ROOT/scripts/render/conformance-stats.sh" includes
bash "$ROOT/scripts/render/perf-assets.sh"
bash "$ROOT/scripts/render/cohort-bench.sh"
bash "$ROOT/scripts/render/storage-bench.sh"
bash "$ROOT/scripts/render/access-index-bench.sh"
bash "$ROOT/scripts/render/access-path-bench.sh"
bash "$ROOT/scripts/render/perf-gate-bench.sh"
bash "$ROOT/scripts/render/care-caseload-bench.sh"
bash "$ROOT/scripts/render/multimedia-bench.sh"
bash "$ROOT/scripts/render/release-benchmark.sh"
bash "$ROOT/scripts/render/postgres-memory.sh"

# 2. Clean + recreate _site.
rm -rf "$OUT"
mkdir -p "$OUT"

# 3. Landing at the site root (relative-URL HTML, so no base-path rewriting);
#    conformance markers filled from the committed artifacts.
cp -R "$ROOT/website/landing/." "$OUT/"
bash "$ROOT/scripts/render/conformance-stats.sh" fill-html "$OUT/index.html"
#    The brand directory reaches the site root beside the landing's own
#    assets, and two markers of the landing pages are rendered, a marker
#    nothing renders failing the build: {{version:ferroehr}} becomes the
#    [workspace.package] version of the root Cargo.toml, so the hero badge
#    names the release main carries, and {{hash:style.css}} the first twelve
#    hex digits of the stylesheet's sha256, so a browser that cached an older
#    stylesheet fetches the new one with the new page.
mkdir -p "$OUT/assets"
cp -R "$ROOT/assets/brand" "$OUT/assets/"
product_version="$(workspace_version)"
[[ -n "$product_version" ]] || { echo "build-site: Cargo.toml has no [workspace.package] version" >&2; exit 1; }
style_hash="$(shasum -a 256 "$OUT/style.css" | cut -c1-12)"
for page in "$OUT"/*.html; do
  VERSION="$product_version" STYLE_HASH="$style_hash" perl -pi -e \
    's/\{\{version:ferroehr\}\}/$ENV{VERSION}/g; s/\{\{hash:style\.css\}\}/$ENV{STYLE_HASH}/g' "$page"
  if grep -q '{{' "$page"; then
    echo "build-site: $page keeps a marker nothing renders" >&2
    exit 1
  fi
done

# 4. The dev book at /docs/dev/.
build_book "$SITE_BASE/docs/dev/" "$OUT/docs/dev"

# 5. Version manifest (docs-dist copy wins in --full; else the in-repo dev stub).
VERSIONS_SRC="$ROOT/website/versions.json"
if [[ "$MODE" == "--full" && -f "$ROOT/docs-dist/versions.json" ]]; then
  VERSIONS_SRC="$ROOT/docs-dist/versions.json"
fi
#    Entries in docs-dist were written under whatever base the site used at the
#    time — `/ehrbase-rs` before the rename, `/ferroehr` before the ferroehr.eu
#    cutover — so their `path` values go stale on every move. Re-anchor each one
#    to the CURRENT SITE_BASE by keeping only the `/docs/<id>/` tail, which is
#    invariant. The frozen trees themselves are NOT rebuilt ("generate once"):
#    their internal links are relative, so only this manifest needs re-anchoring.
#    `sub` anchors on the first `/docs/` and keeps its tail, so a path already
#    written under the current base re-anchors to itself: idempotent.
jq --indent 2 --arg base "$SITE_BASE" '
  .versions |= map(
    if (.path | type) == "string" and (.path | test("/docs/"))
    then .path = $base + (.path | sub("^.*?(?=/docs/)"; ""))
    else . end
  )
' "$VERSIONS_SRC" > "$OUT/versions.json"

if [[ "$MODE" != "--full" ]]; then
  # The landing page links to /docs/latest/; alias it to the dev book so the
  # dev-only tree is self-consistent and the link gate stays meaningful.
  mkdir -p "$OUT/docs/latest"
  cp -R "$OUT/docs/dev/." "$OUT/docs/latest/"
  log "injecting per-page search metadata"
  cargo run -q -p docs-meta -- "$OUT" "$SITE_ORIGIN" "$SITE_BASE"
  log "dev-only site assembled at $OUT (latest aliased to dev)"
  exit 0
fi

# ── --full: frozen versions + latest + sitemap ──────────────────────────────

# 6. Materialize frozen /docs/vX.Y.Z/ trees from the docs-dist worktree.
if [[ -d "$ROOT/docs-dist/docs" ]]; then
  log "copying frozen versions from docs-dist"
  cp -R "$ROOT/docs-dist/docs/." "$OUT/docs/"
  # Each frozen tree carries mdBook's generated 404.html, whose asset and home
  # links are absolute and were baked with the base path in force when that
  # version was cut (`/ehrbase-rs/...`, then `/ferroehr/...`). Re-anchor those
  # to the CURRENT base in the ASSEMBLED OUTPUT only — docs-dist is untouched,
  # so "generate once, never rebuilt" still holds for the frozen trees.
  log "re-anchoring absolute links in frozen trees"
  # A legacy base is exactly one path segment between the quote and `/docs/`; an
  # already-correct `"/docs/..."` has no such segment and is left alone, and a
  # path already under the current base rewrites to itself — so this is
  # idempotent. Two expressions rather than a `["']` class so the pattern stays
  # readable under shell quoting, and BSD and GNU sed agree on it.
  patched=0
  while IFS= read -r html; do
    sed -E -e 's#"/[A-Za-z0-9._-]+/docs/#"'"$SITE_BASE"'/docs/#g' \
           -e "s#'/[A-Za-z0-9._-]+/docs/#'${SITE_BASE}/docs/#g" \
           "$html" > "$html.reanchored"
    if cmp -s "$html" "$html.reanchored"; then
      rm -f "$html.reanchored"
    else
      mv "$html.reanchored" "$html"
      patched=$((patched + 1))
    fi
  done < <(find "$OUT/docs" -name '*.html')
  echo "  re-anchored $patched file(s)"
else
  log "no docs-dist worktree — skipping frozen versions (dev-only content only)"
fi

# 7. /docs/latest/ is a copy of the newest frozen release (#7498). The frozen
# tree is the release's book as it was cut, so no tag checkout or rebuild is
# needed; the deploy job's shallow checkout carries no tags, and the tag build
# this replaced fell back to aliasing the dev book on every deploy.
# An unreadable manifest, an absent `latest`, or `latest: "dev"` all yield the
# empty string, and with no frozen tree for it /docs/latest/ aliases dev.
LATEST_TAG="$(jq -r 'if (.latest // "") == "dev" then "" else (.latest // "") end' \
  "$OUT/versions.json" 2>/dev/null || true)"
mkdir -p "$OUT/docs/latest"
if [[ -n "$LATEST_TAG" && -d "$OUT/docs/$LATEST_TAG" ]]; then
  log "copying /docs/latest/ from the frozen $LATEST_TAG"
  cp -R "$OUT/docs/$LATEST_TAG/." "$OUT/docs/latest/"
else
  log "no frozen latest release; aliasing /docs/latest/ to the dev book"
  cp -R "$OUT/docs/dev/." "$OUT/docs/latest/"
fi

# Per-page search metadata (canonical + description + Open Graph +
# BreadcrumbList) — see tools/docs-meta for why this runs over the built HTML
# rather than the mdBook theme. Idempotent.
log "injecting per-page search metadata"
cargo run -q -p docs-meta -- "$OUT" "$SITE_ORIGIN" "$SITE_BASE"

# 7b. Superseded patch books become redirects (#7498). GitHub Pages refuses a
# published site over 1 GB (docs.github.com, "GitHub Pages limits"), and the
# full frozen set passed it. A frozen vX.Y.Z whose minor has a newer frozen
# patch keeps every page URL as a stub that redirects to the same page of the
# newest patch, or to that book's start page where the page no longer exists.
# The assembled output alone changes; docs-dist keeps every book as cut.
redirect_stub() {
  local target="$1" from="$2" to="$3" canonical="$SITE_ORIGIN$1"
  cat <<EOF
<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>FerroEHR $from documentation: served by $to</title>
<meta name="robots" content="noindex,follow">
<link rel="canonical" href="$canonical">
<meta http-equiv="refresh" content="0; url=$target">
<script>location.replace("$target" + location.hash);</script>
</head>
<body>
<p>The $from documentation is served by the $to documentation, the newest patch release of its minor version: <a href="$target">$target</a>.</p>
</body>
</html>
EOF
}
collapsed=0
keep=""
# Newest first, so the first book of each minor is the one the rest serve from.
while IFS= read -r version; do
  [[ "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || continue
  if [[ "${keep%.*}" != "${version%.*}" ]]; then
    keep="$version"
    continue
  fi
  tree="$OUT/docs/$version"
  stubs="$(mktemp -d)"
  while IFS= read -r html; do
    rel="${html#"$tree"/}"
    target="$SITE_BASE/docs/$keep/$rel"
    [[ -f "$OUT/docs/$keep/$rel" ]] || target="$SITE_BASE/docs/$keep/"
    mkdir -p "$stubs/$(dirname "$rel")"
    redirect_stub "$target" "$version" "$keep" > "$stubs/$rel"
  done < <(find "$tree" -name '*.html')
  rm -rf "$tree"
  mv "$stubs" "$tree"
  chmod 755 "$tree"
  collapsed=$((collapsed + 1))
done < <(find "$OUT/docs" -mindepth 1 -maxdepth 1 -type d -name 'v*' -exec basename {} \; | sort -r -V)
echo "  redirected $collapsed superseded patch book(s) to the newest patch of their minor"

# 8. sitemap.xml — landing + the pages of /docs/latest/ only (§2d).
log "generating sitemap.xml"
{
  echo '<?xml version="1.0" encoding="UTF-8"?>'
  echo '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">'
  host="${SITE_ORIGIN}${SITE_BASE}"
  echo "  <url><loc>${host}/</loc></url>"
  if [[ -d "$OUT/docs/latest" ]]; then
    find "$OUT/docs/latest" -name '*.html' | sort | while IFS= read -r f; do
      rel="${f#"$OUT"}"
      echo "  <url><loc>${host}${rel}</loc></url>"
    done
  fi
  echo '</urlset>'
} > "$OUT/sitemap.xml"

# 9. robots.txt — disallow dev + every archived non-latest version (§2d).
log "writing robots.txt disallows"
{
  echo '# Generated by scripts/site/build.sh --full.'
  echo 'User-agent: *'
  echo 'Allow: /'
  echo "Disallow: ${SITE_BASE}/docs/dev/"
  # Every archived non-latest version. An unreadable or malformed manifest emits
  # nothing rather than failing the build — the same tolerance the `latest` read
  # above has, since robots.txt disallows are an SEO nicety, not correctness.
  jq -r --arg base "$SITE_BASE" '
    .latest as $latest
    | .versions[]?
    | select(.aliasOf == null and .id != "dev" and .id != "latest" and .id != $latest)
    | "Disallow: \($base)/docs/\(.id)/"
  ' "$OUT/versions.json" 2>/dev/null || true
  echo ""
  echo "Sitemap: ${SITE_ORIGIN}${SITE_BASE}/sitemap.xml"
} > "$OUT/robots.txt"

log "full site assembled at $OUT"
