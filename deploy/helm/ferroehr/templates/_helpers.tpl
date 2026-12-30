{{/*
Expand the name of the chart.
*/}}
{{- define "ferroehr.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Fully qualified app name (max 63 chars for DNS labels).
*/}}
{{- define "ferroehr.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Chart name and version, for the helm.sh/chart label.
*/}}
{{- define "ferroehr.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels.
*/}}
{{- define "ferroehr.labels" -}}
helm.sh/chart: {{ include "ferroehr.chart" . }}
{{ include "ferroehr.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: ferroehr
{{- end }}

{{/*
Selector labels.
*/}}
{{- define "ferroehr.selectorLabels" -}}
app.kubernetes.io/name: {{ include "ferroehr.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
ServiceAccount name.
*/}}
{{- define "ferroehr.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "ferroehr.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
The container port the ops-introspection surface (prometheus / metrics / info /
env / loggers) is reachable on. When management.listen is set the surface runs on
its own listener; otherwise it shares the main API port. The health probes are
never on this port-selection path: they are always served on the main HTTP port.
*/}}
{{- define "ferroehr.managementPort" -}}
{{- include "ferroehr.managementOwnPort" . | default 8080 }}
{{- end }}

{{/*
The port of the management surface's own listener, read from
config.management.listen (`address:port`); empty when the surface shares the
main API listener.
*/}}
{{- define "ferroehr.managementOwnPort" -}}
{{- with .Values.config.management.listen }}
{{- regexFind "[0-9]+$" (toString .) }}
{{- end }}
{{- end }}

{{/*
The container image reference.

A digest wins over a tag, and the separator differs: `repository@sha256:…` versus
`repository:tag`. A digest is what a build-provenance attestation is made over, so
deploying by digest is what makes `gh attestation verify` bind to the image that
is actually running — a tag can be moved after it is verified.

`sha256:` is accepted with or without the prefix, because both spellings are in
circulation and the one-character difference between them is an unhelpful way to
fail a deployment.
*/}}
{{- define "ferroehr.image" -}}
{{- if .Values.image.digest }}
{{- $digest := .Values.image.digest }}
{{- if not (hasPrefix "sha256:" $digest) }}{{- $digest = printf "sha256:%s" $digest }}{{- end }}
{{- printf "%s@%s" .Values.image.repository $digest }}
{{- else }}
{{- printf "%s:%s" .Values.image.repository (.Values.image.tag | default .Chart.AppVersion) }}
{{- end }}
{{- end }}

{{/*
The chart-managed Secret name (env-borne secrets: DB DSN, passphrases, keys).
*/}}
{{- define "ferroehr.secretName" -}}
{{- printf "%s-env" (include "ferroehr.fullname" .) }}
{{- end }}

{{/*
The chart-managed config-files Secret name (mounted TOML/PEM at /etc/ferroehr).
*/}}
{{- define "ferroehr.configSecretName" -}}
{{- printf "%s-config" (include "ferroehr.fullname" .) }}
{{- end }}

{{/*
Whether any storage domain carries an INLINE DSN the chart must put in its own
Secret. One helper rather than a branch per domain, so a new domain is a values
block and a name in the list.
*/}}
{{- define "ferroehr.hasInlineDomainDsn" -}}
{{- $found := false -}}
{{- range $domain := list "clinical" "party" "audit" -}}
{{- $dsn := index $.Values.database $domain -}}
{{- if and (not $dsn.existingSecret) $dsn.url -}}
{{- $found = true -}}
{{- end -}}
{{- end -}}
{{- if $found -}}
true
{{- end -}}
{{- end }}

{{/*
Whether any storage domain names an operator-supplied Secret, its runtime DSN
or its database's migration DSN, which the chart projects as a file without
creating a Secret of its own.
*/}}
{{- define "ferroehr.hasDomainSecret" -}}
{{- $found := false -}}
{{- range $domain := list "clinical" "party" "audit" -}}
{{- $dsn := index $.Values.database $domain -}}
{{- if or $dsn.existingSecret $dsn.migrateExistingSecret $dsn.verifyExistingSecret -}}
{{- $found = true -}}
{{- end -}}
{{- end -}}
{{- if $found -}}
true
{{- end -}}
{{- end }}

{{/*
Whether the chart-managed env Secret has any content (so we only create/mount it
when there is at least one secret value to carry).
*/}}
{{- define "ferroehr.hasChartSecret" -}}
{{- $inlineDb := and (not .Values.database.existingSecret) .Values.database.url }}
{{- $inlineDomain := include "ferroehr.hasInlineDomainDsn" . }}
{{- $inlineMigrate := and (not .Values.database.migrateExistingSecret) .Values.database.migrateUrl }}
{{- if or $inlineDb (eq $inlineDomain "true") $inlineMigrate .Values.secrets.basicUserPasswordHashes .Values.secrets.signingKeyPassphrase .Values.secrets.auditFhirFeedUrl .Values.secrets.multimediaAccessKeyId .Values.secrets.multimediaSecretAccessKey .Values.secrets.multimediaAzureAccountKey .Values.secrets.multimediaAzureSasToken .Values.secrets.multimediaGcsCredential .Values.secrets.terminologyClientSecret .Values.secrets.ehrIndexClientSecret -}}
true
{{- end -}}
{{- end }}

{{/*
Whether any secret is carried as a FILE rather than an env value. A secret whose
config key has a `*_file` sibling is mounted from a read-only volume, which the
OWASP Kubernetes Security Cheat Sheet prefers over an environment variable
(https://cheatsheetseries.owasp.org/cheatsheets/Kubernetes_Security_Cheat_Sheet.html).
*/}}
{{- define "ferroehr.hasFileSecrets" -}}
{{- if or (eq (include "ferroehr.hasChartFileSecrets" .) "true") .Values.database.existingSecret (eq (include "ferroehr.hasDomainSecret" .) "true") .Values.database.migrateExistingSecret .Values.database.verifyExistingSecret -}}
true
{{- end -}}
{{- end }}

{{/*
Whether the CHART-MANAGED Secret carries any file-borne key. Distinct from
`hasFileSecrets`: an operator-supplied `database.existingSecret` puts a file in the
mount without the chart's own Secret existing at all, and projecting a source that
names a Secret nothing created makes the pod fail to mount.
*/}}
{{- define "ferroehr.hasChartFileSecrets" -}}
{{- $inlineDb := and (not .Values.database.existingSecret) .Values.database.url -}}
{{- $inlineDomain := include "ferroehr.hasInlineDomainDsn" . -}}
{{- $inlineMigrate := and (not .Values.database.migrateExistingSecret) .Values.database.migrateUrl -}}
{{- if or $inlineDb (eq $inlineDomain "true") $inlineMigrate .Values.secrets.signingKeyPassphrase .Values.secrets.multimediaSecretAccessKey .Values.secrets.multimediaAzureAccountKey .Values.secrets.multimediaAzureSasToken .Values.secrets.multimediaGcsCredential .Values.secrets.terminologyClientSecret .Values.secrets.ehrIndexClientSecret .Values.secrets.basicUserPasswordHashes -}}
true
{{- end -}}
{{- end }}

{{/*
Refuses values that do not name the database logins: one Secret for each of the
four, or `database.singleCredential` and none beside it. A values file written
for the single login of an earlier chart is refused here, and the message says
what to set. So is a verifier for a server that applies its migrations, and one
Secret under the name of two logins.
*/}}
{{- define "ferroehr.databaseLogins" -}}
{{- $db := .Values.database -}}
{{- $job := .Values.migrations.job -}}
{{- if $db.singleCredential -}}
{{- $named := list -}}
{{- range $domain := list "clinical" "party" "audit" -}}
{{- $dsn := index $db $domain -}}
{{- range $key := list "existingSecret" "url" "migrateExistingSecret" "verifyExistingSecret" -}}
{{- if get $dsn $key -}}{{- $named = append $named (printf "database.%s.%s" $domain $key) -}}{{- end -}}
{{- end -}}
{{- end -}}
{{- range $key := list "migrateExistingSecret" "migrateUrl" "verifyExistingSecret" -}}
{{- if get $db $key -}}{{- $named = append $named (printf "database.%s" $key) -}}{{- end -}}
{{- end -}}
{{- if $job.existingSecret -}}{{- $named = append $named "migrations.job.existingSecret" -}}{{- end -}}
{{- if $named -}}
{{- fail (printf "database.singleCredential=true runs everything on the one login of database.existingSecret, and these values name another login too: %s. Drop them, or drop database.singleCredential to run on separate logins." (join ", " $named)) -}}
{{- end -}}
{{- else -}}
{{- $applies := eq (dig "database" "migrations" "verify" .Values.config) "apply" -}}
{{- $missing := list -}}
{{- if not (or $db.existingSecret $db.url $db.clinical.existingSecret $db.clinical.url) -}}
{{- $missing = append $missing "database.existingSecret (the login ferroehr_clinical)" -}}
{{- end -}}
{{- if not (or $db.party.existingSecret $db.party.url) -}}
{{- $missing = append $missing "database.party.existingSecret (the login ferroehr_party)" -}}
{{- end -}}
{{- if and $applies (not (or $db.migrateExistingSecret $db.migrateUrl)) -}}
{{- $missing = append $missing "database.migrateExistingSecret (the login ferroehr_migrator, since config.database.migrations is apply)" -}}
{{- else if not (or $db.verifyExistingSecret $db.migrateExistingSecret $db.migrateUrl) -}}
{{- $missing = append $missing "database.verifyExistingSecret (the login ferroehr_verifier)" -}}
{{- end -}}
{{- if and $job.enabled (not $job.existingSecret) -}}
{{- $missing = append $missing "migrations.job.existingSecret (the login ferroehr_migrator)" -}}
{{- end -}}
{{- if $missing -}}
{{- fail (printf "the database has separate logins, each with a Secret that holds its DSN, and these values do not name: %s. The file separate-logins.sql of the release makes the logins, on a new database and on one that ran on a single login (https://ferroehr.eu/docs/latest/installation/kubernetes.html#the-four-database-logins). For a trial without patient data on one login, set database.singleCredential=true." (join ", " $missing)) -}}
{{- end -}}
{{- if $applies -}}
{{- $verifiers := list -}}
{{- if $db.verifyExistingSecret -}}{{- $verifiers = append $verifiers "database.verifyExistingSecret" -}}{{- end -}}
{{- range $domain := list "clinical" "party" "audit" -}}
{{- if (index $db $domain).verifyExistingSecret -}}{{- $verifiers = append $verifiers (printf "database.%s.verifyExistingSecret" $domain) -}}{{- end -}}
{{- end -}}
{{- if $verifiers -}}
{{- fail (printf "config.database.migrations=apply lets the server apply the migrations, and these values give it a login that can only read which ran: %s. Drop config.database.migrations, so that the migration Job applies them, or drop these values." (join ", " $verifiers)) -}}
{{- end -}}
{{- end -}}
{{- $logins := dict -}}
{{- range $login := list
      (list "database.existingSecret" $db.existingSecret $db.existingSecretKey)
      (list "database.party.existingSecret" $db.party.existingSecret $db.party.existingSecretKey)
      (list "database.verifyExistingSecret" $db.verifyExistingSecret $db.verifyExistingSecretKey)
      (list "migrations.job.existingSecret" $job.existingSecret $job.existingSecretKey) -}}
{{- if index $login 1 -}}
{{- $place := printf "%s/%s" (index $login 1) (index $login 2) -}}
{{- if hasKey $logins $place -}}
{{- fail (printf "%s and %s name the same key of the same Secret (%s), and each is the DSN of a login of its own. Give each login its own Secret, or its own key." (get $logins $place) (index $login 0) $place) -}}
{{- end -}}
{{- $_ := set $logins $place (index $login 0) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end }}

{{/*
The directory the file-borne secrets are mounted at. Deliberately NOT under
/etc/ferroehr: that path is the config projection the server reads its files
from, and a secrets subdirectory there would sit among them.
*/}}
{{- define "ferroehr.secretMountPath" -}}
/etc/ferroehr-secrets
{{- end }}

{{/*
The database CA (`database.caConfigMap`): the volume and its read-only mount
at the directory a DSN's `sslrootcert=/etc/ferroehr-db-ca/ca.crt` names, for
every pod that opens a database connection (PostgreSQL 18 docs, "SSL Support"
§ Certificate Verification: verify-full checks the chain and the host name).
*/}}
{{- define "ferroehr.dbCaMount" -}}
- name: db-ca
  mountPath: /etc/ferroehr-db-ca
  readOnly: true
{{- end }}

{{- define "ferroehr.dbCaVolume" -}}
- name: db-ca
  configMap:
    name: {{ .Values.database.caConfigMap }}
    defaultMode: 0444
    items:
      - key: {{ .Values.database.caConfigMapKey }}
        path: ca.crt
{{- end }}

{{/*
Secret-shaped leaf key names, as one regex. A ConfigMap is not a sensitive
object — it is readable with namespace read, collected by backup tooling that
excludes Secrets, and not covered by Secret encryption at rest — so a credential
must never reach one (Kubernetes ConfigMap docs: "A ConfigMap is not designed to
hold large chunks of data … If you want to store data that is confidential, use
a Secret", https://kubernetes.io/docs/concepts/configuration/configmap/).

Deny-by-default is the point: matching on the NAME rather than on a fixed list of
today's keys is what makes a secret key added to the server's config tree
tomorrow fail the render instead of leaking silently. The `_file`/`_path`/`_dir`
suffixes are the one exemption class, and they are provably safe: those keys hold
a PATH, never a credential.
*/}}
{{- define "ferroehr.secretKeyPattern" -}}
(password|passphrase|secret|credential|private_key|api_key|account_key|(^|_)token$)
{{- end }}

{{/*
Recursive scan of a config subtree for secret-bearing keys, emitting one
`class\tpath\tremedy` line per finding. Call with (dict "node" <tree> "path" "").

Two classes, because there are two right answers. `routed` = the chart already
carries this secret through a `secrets:` key, so a value under `config:` is an
operator mistake and the render fails naming the key that belongs there.
`unrouted` = no `secrets:` route exists, so the whole rendered ferroehr.toml moves
into the chart Secret and no ConfigMap is created — the safe direction, taken
automatically, for a key nobody has routed yet.

NOTE: the `unrouted` class currently has NO members — every secret the server
models now has either a `*_file` sibling or a Secret-borne env route, including a
Basic user's hash since `password_hash_file` landed. The branch is kept precisely
because that can change: a secret key added upstream with no file sibling must
fail safe by default rather than land in a ConfigMap, and deleting the branch is
what would make the next one leak.

A boolean leaf is never judged: no credential is a boolean, and
`api.cors.allow_credentials` would otherwise move the whole config into the
Secret (#7326).

The SecretUrl leaves are matched by PATH because their name (`url`) carries
no shape a classifier can see — a URL's userinfo component is the credential.
*/}}
{{- define "ferroehr.secretScan" -}}
{{- $urlPaths := list "database.url" "database.migrate_url" "database.clinical.url" "database.party.url" "database.audit.url" "database.clinical.migrate_url" "database.party.migrate_url" "database.audit.migrate_url" "audit.fhir_feed.endpoint.url" -}}
{{- $node := .node -}}
{{- $path := .path -}}
{{- $kind := kindOf $node -}}
{{- if eq $kind "map" -}}
{{- range $key, $value := $node -}}
{{- $child := ternary $key (printf "%s.%s" $path $key) (eq $path "") -}}
{{- /* A table is walked, never judged by its name: `credentials` holds a
       Basic password and a grant, each a leaf this scan judges on its own. */ -}}
{{- if or (has $child $urlPaths) (and (ne (kindOf $value) "map") (ne (kindOf $value) "bool") (regexMatch (include "ferroehr.secretKeyPattern" $) $key) (not (regexMatch "(_file|_path|_dir)$" $key))) -}}
{{- printf "%s\t%s\t%s\n" (include "ferroehr.secretClass" $key) $child (include "ferroehr.secretRemedy" $key) -}}
{{- else -}}
{{- include "ferroehr.secretScan" (dict "node" $value "path" $child) -}}
{{- end -}}
{{- end -}}
{{- else if eq $kind "slice" -}}
{{- range $index, $value := $node -}}
{{- include "ferroehr.secretScan" (dict "node" $value "path" (printf "%s[%d]" $path $index)) -}}
{{- end -}}
{{- end -}}
{{- end }}

{{/*
Whether the chart has a dedicated `secrets:` route for a secret-bearing config
key, keyed on its leaf name. Unknown ⇒ `unrouted`, which is what makes a secret
key added upstream tomorrow move to the Secret instead of leaking.
*/}}
{{- define "ferroehr.secretClass" -}}
{{- if has . (list "url" "key_passphrase" "secret_access_key" "account_key" "sas_token" "credential" "client_secret" "password_hash") -}}
routed
{{- else -}}
unrouted
{{- end -}}
{{- end }}

{{/*
The `secrets:` key that carries a routed secret, keyed on its leaf name.
*/}}
{{- define "ferroehr.secretRemedy" -}}
{{- $routes := dict
  "url" "route it through the matching `secrets:` key — `auditFhirFeedUrl` (env; that key still has no `*_file` sibling), or `database.existingSecret` for the shared DSN (mounted via database.url_file) and `database.<domain>.existingSecret` for one storage domain's own (mounted via database.<domain>.url_file)"
  "key_passphrase" "set `secrets.signingKeyPassphrase` instead"
  "secret_access_key" "set `secrets.multimediaSecretAccessKey` instead"
  "account_key" "set `secrets.multimediaAzureAccountKey` instead"
  "sas_token" "set `secrets.multimediaAzureSasToken` instead"
  "credential" "set `secrets.multimediaGcsCredential` instead"
  "client_secret" "set `secrets.terminologyClientSecret` (for [terminology.endpoint.credentials.oauth]) or `secrets.ehrIndexClientSecret` (for [pixm.endpoint.credentials.oauth]) instead"
  "password_hash" "set `secrets.basicUserPasswordHashes.<user>` instead, and leave only `user` under `config:` (the chart mounts the hash and injects password_hash_file)"
-}}
{{- get $routes . | default "no `secrets:` route exists for this key" -}}
{{- end }}

{{/*
"true" when the rendered ferroehr.toml carries a secret the chart cannot route
elsewhere, in which case it is delivered by the Secret and NO ConfigMap exists.
*/}}
{{- define "ferroehr.configInSecret" -}}
{{- $findings := include "ferroehr.secretScan" (dict "node" (omit .Values.config "files") "path" "") | trim -}}
{{- range $finding := splitList "\n" $findings -}}
{{- if hasPrefix "unrouted\t" $finding -}}
true
{{- end -}}
{{- end -}}
{{- end }}

{{/*
The rendered ferroehr.toml body: `.Values.config` minus the separately-mounted
`files`, with the file-borne secret PATHS the chart owns injected, and a routed
secret VALUE refused outright.
*/}}
{{- define "ferroehr.configToml" -}}
{{- $config := omit .Values.config "files" -}}

{{/* EHDS Annex II 1.2: an installation that follows the quickstart rather than
     the instructions for use must not run the sandbox posture by default, so the
     chart has no default and refuses to render until the operator names one. */}}
{{- if not (dig "deployment" "profile" "" $config) -}}
{{- fail "config.deployment.profile is unset, and the chart has no default: choose the posture this installation runs. `sandbox` must not hold real patient data (the server names every missing separation on every boot); `production` refuses to boot while a separation is missing (start from values-production.yaml). Set it in your values file or with --set config.deployment.profile=sandbox|production." -}}
{{- end -}}
{{/* Without a journal nobody is told what a restore brought back, so under `production`
     that is chosen in the values of the site and never by the chart (#8361). */}}
{{- if and (eq (dig "deployment" "profile" "" $config) "production") (not .Values.recovery.journalExistingClaim) (not (has "withdrawals_not_kept" (dig "deployment" "accepts" (list) $config))) -}}
{{- fail "recovery.journalExistingClaim is empty under config.deployment.profile=production: after a restore nobody would know which records were erased, who opted out and whose access ended since the backup. Name a claim on other storage than the database's, with recovery.keyExistingSecret and config.recovery.keep_days, or say in your own values that you go without: add withdrawals_not_kept to config.deployment.accepts." -}}
{{- end -}}
{{- $findings := include "ferroehr.secretScan" (dict "node" $config "path" "") | trim -}}
{{- $lines := list -}}
{{- range $finding := splitList "\n" $findings -}}
{{- $parts := splitn "\t" 3 $finding -}}
{{- if eq $parts._0 "routed" -}}
{{- $lines = append $lines (printf "  - config.%s: %s" $parts._1 $parts._2) -}}
{{- end -}}
{{- end -}}
{{- if $lines -}}
{{- fail (printf "refusing to render a secret into the ConfigMap (a ConfigMap is not a sensitive object — it is readable with namespace read, collected by tooling that skips Secrets, and not covered by Secret encryption at rest):\n%s" (join "\n" $lines)) -}}
{{- end -}}
{{- $rendered := deepCopy $config -}}
{{- /* Who applies the migrations follows from the logins: the migration Job, so
       the server verifies, or the server itself on a single login. A values
       file that says otherwise keeps its word. */ -}}
{{- include "ferroehr.databaseLogins" . -}}
{{- if not (hasKey $rendered "database") -}}{{- $_ := set $rendered "database" (dict) -}}{{- end -}}
{{- if not (hasKey (get $rendered "database") "migrations") -}}
{{- $_ := set (get $rendered "database") "migrations" (ternary "apply" "verify" .Values.database.singleCredential) -}}
{{- end -}}
{{- range $user, $hash := .Values.secrets.basicUserPasswordHashes -}}
{{- $users := dig "auth" "basic" "users" (list) $rendered -}}
{{- $matched := false -}}
{{- range $entry := $users -}}
{{- if eq (get $entry "user") $user -}}
{{- $_ := set $entry "password_hash_file" (printf "%s/auth.basic.users.%s.password_hash" (include "ferroehr.secretMountPath" $) $user) -}}
{{- $matched = true -}}
{{- end -}}
{{- end -}}
{{- if not $matched -}}
{{- fail (printf "secrets.basicUserPasswordHashes.%s has no matching entry at config.auth.basic.users[] with user: %s (declare the user there; only the hash belongs in secrets:)" $user $user) -}}
{{- end -}}
{{- end -}}
{{- if .Values.secrets.terminologyClientSecret -}}
{{- $oauth := dig "terminology" "endpoint" "credentials" "oauth" "" $rendered -}}
{{- if not (kindIs "map" $oauth) -}}
{{- fail "secrets.terminologyClientSecret is set and config.terminology.endpoint.credentials.oauth declares no grant (declare its token_endpoint or issuer and its client_id there; only the secret belongs here)" -}}
{{- end -}}
{{- $_ := set $oauth "client_secret_file" (printf "%s/terminology.server.oauth.client_secret" (include "ferroehr.secretMountPath" $)) -}}
{{- end -}}
{{- if .Values.secrets.ehrIndexClientSecret -}}
{{- $oauth := dig "pixm" "endpoint" "credentials" "oauth" "" $rendered -}}
{{- if not (kindIs "map" $oauth) -}}
{{- fail "secrets.ehrIndexClientSecret is set and config.pixm.endpoint.credentials.oauth holds no grant (declare its token_endpoint or issuer and its client_id there; only the secret belongs here)" -}}
{{- end -}}
{{- $_ := set $oauth "client_secret_file" (printf "%s/ehr_index.oauth.client_secret" (include "ferroehr.secretMountPath" $)) -}}
{{- end -}}
{{- /* The subject index. With ferropix.enabled the in-cluster FerroPIX is
       the IHE patient identity source, injected as the terminology server is
       below, and a subject_index or pixm.endpoint.url the operator also wrote is
       refused for the same reason. Without it the values must name a source or
       the local opt-in, because the server refuses to boot on neither. */ -}}
{{- if not (hasKey $rendered "record") -}}{{- $_ := set $rendered "record" (dict) -}}{{- end -}}
{{- $record := get $rendered "record" -}}
{{- $pixm := get $rendered "pixm" | default dict -}}
{{- $pixmEndpoint := get $pixm "endpoint" | default dict -}}
{{- if $.Values.ferropix.enabled -}}
{{- if or (hasKey $record "subject_index") (hasKey $pixmEndpoint "url") -}}
{{- fail "ferropix.enabled=true already points the subject index at the in-cluster FerroPIX (config.record.subject_index = \"pixm\" and config.pixm.endpoint.url), so declaring either too is two answers to one question: drop them, or set ferropix.enabled=false to name another identity source or subject_index = \"local\"." -}}
{{- end -}}
{{- $_ := set $record "subject_index" "pixm" -}}
{{- $_ := set $pixmEndpoint "url" (include "ferropix.fhirBaseUrl" (dict "Values" $.Values.ferropix "Release" $.Release "Chart" (dict "Name" "ferropix"))) -}}
{{- $_ := set $pixm "endpoint" $pixmEndpoint -}}
{{- $_ := set $rendered "pixm" $pixm -}}
{{- else if not (or (eq (toString (get $record "subject_index")) "local") (get $pixmEndpoint "url")) -}}
{{- fail "ferropix.enabled=false and the configuration names no patient identity source: set config.record.subject_index=pixm with config.pixm.endpoint.url and config.pixm.assigning_authority (an IHE PIXm endpoint), or opt in to the in-instance map with config.record.subject_index=local for a FerroEHR run on its own, or set ferropix.enabled=true." -}}
{{- end -}}
{{- if and $.Values.terminology.enabled $.Values.terminology.wireCdr -}}
{{- /* The in-cluster FerroTERM is wired the same way the mounted secret paths
       above are: by injection, so the Service address and the workload that
       answers it are one decision. An operator who declared the server URL
       by hand meant a different server, and silently replacing it
       would point binding resolution somewhere they did not choose.

       Every key this block WRITES is refused when the operator wrote it too.
       An injection that overwrites is indistinguishable from one that agrees:
       the render succeeds either way and the value an operator reads back in
       their own values file is not the value the server runs on. The chart's
       own `config.terminology` defaults therefore declare neither `url` nor
       `on_error` — a defaulted key cannot be told apart from a typed one, and
       the server's own defaults (no server, accept) are what is left to it. */ -}}
{{- if not (hasKey $rendered "terminology") -}}{{- $_ := set $rendered "terminology" (dict) -}}{{- end -}}
{{- $server := get $rendered "terminology" -}}
{{- $serverEndpoint := get $server "endpoint" | default dict -}}
{{- $onError := ternary "refuse" "accept" $.Values.terminology.failOnError -}}
{{- if hasKey $serverEndpoint "url" -}}
{{- fail "terminology.enabled=true already points config.terminology.endpoint.url at the in-cluster FerroTERM Service, so declaring it in values too is two answers to one question: drop config.terminology.endpoint.url, or set terminology.wireCdr=false to keep your own server and run FerroTERM unwired." -}}
{{- end -}}
{{- if and (hasKey $server "on_error") (ne (toString (get $server "on_error")) $onError) -}}
{{- fail (printf "config.terminology.on_error=%v contradicts terminology.failOnError=%v, and the wiring injects on_error = %s — the rendered ferroehr.toml would carry a fail posture your values file denies. Drop config.terminology.on_error and set terminology.failOnError, or set terminology.wireCdr=false to keep your own [terminology]." (get $server "on_error") $.Values.terminology.failOnError $onError) -}}
{{- end -}}
{{- $_ := set $serverEndpoint "url" (printf "http://%s:%v/r4b" (include "ferroehr.terminologyFullname" $) $.Values.terminology.service.port) -}}
{{- $_ := set $server "endpoint" $serverEndpoint -}}
{{- $_ := set $server "on_error" $onError -}}
{{- end -}}
{{- /* The usage report: the switch is the top-level usageReport.enabled value,
       and the deployment kind the report states is always `helm` under this
       chart. Both keys are injected, so an operator who also wrote either under
       config.usage_report is refused, for the reason the terminology injection
       above gives: an injection that overwrites cannot be told apart from one
       that agrees. The endpoint passes through config untouched. */ -}}
{{- if not (hasKey $rendered "usage_report") -}}{{- $_ := set $rendered "usage_report" (dict) -}}{{- end -}}
{{- $usageReport := get $rendered "usage_report" -}}
{{- if or (hasKey $usageReport "enabled") (hasKey $usageReport "deployment") -}}
{{- fail "config.usage_report.enabled or config.usage_report.deployment is set, and the chart injects both: the usage report switch is usageReport.enabled, and the deployment it states is always helm under this chart. Drop the config.usage_report key and set usageReport.enabled instead." -}}
{{- end -}}
{{- $_ := set $usageReport "enabled" $.Values.usageReport.enabled -}}
{{- $_ := set $usageReport "deployment" "helm" -}}
{{- /* The FerroPIX dependency chart reads only its own ferropix.usageReport.enabled,
       so a switched-off release with FerroPIX still reporting is refused rather
       than rendered. */ -}}
{{- if and (not $.Values.usageReport.enabled) $.Values.ferropix.enabled (dig "usageReport" "enabled" true $.Values.ferropix) -}}
{{- fail "usageReport.enabled=false while the FerroPIX dependency (ferropix.enabled) keeps ferropix.usageReport.enabled=true: a dependency chart cannot read this chart's switch, so FerroPIX would still send its usage report. Set ferropix.usageReport.enabled=false as well, or ferropix.enabled=false." -}}
{{- end -}}
{{- include "ferroehr.integers" $rendered -}}
{{- toToml $rendered -}}
{{- end }}

{{/*
Whether the config-files Secret exists: any `config.files` entry, or the whole
rendered TOML having moved there because it carries an unroutable secret.
*/}}
{{- define "ferroehr.hasConfigSecret" -}}
{{- if or .Values.config.files (eq (include "ferroehr.configInSecret" .) "true") -}}
true
{{- end -}}
{{- end }}

{{/*
The pod-level user-namespace field, rendered only when it asks for something
other than the API default.

`hostUsers: false` puts the pod in its own user namespace: container UID 0 maps
to an unprivileged host UID, so capabilities held inside the container are not
capabilities on the node (KEP-127 — keps/sig-node/127-user-namespaces — alpha
v1.25, beta v1.35, stable v1.36, which is this chart's kubeVersion floor, so it
renders ungated).

`hostUsers: true` IS the API default, so it is omitted rather than stated
("Don't specify default values unnecessarily",
https://kubernetes.io/docs/concepts/configuration/overview/). The difference
matters here beyond tidiness: an omitted field lets a future cluster-wide
default apply, while an explicit `true` would pin the pod to the weaker posture
forever.

The `if` lives at each CALL SITE rather than in here, because a helper that
renders nothing still leaves the `nindent` that invoked it — an indented blank
line in every manifest.
*/}}
{{- define "ferroehr.hostUsers" -}}
hostUsers: false
{{- end }}

{{/*
The default topology spread: prefer one replica per node.

Rendered only when the operator supplied no constraints of their own, and
replaced wholesale when they did — a merge of two spreading policies is not a
spreading policy, and the operator's `labelSelector` is the part that would
silently disagree with ours.

`ScheduleAnyway` rather than `DoNotSchedule`: this is an availability
preference, not a placement requirement, and a hard constraint would leave a
replica Pending forever on a single-node cluster instead of running it
(https://kubernetes.io/docs/concepts/scheduling-eviction/topology-spread-constraints/).

`matchLabelKeys: [pod-template-hash]` scopes the skew calculation to the
ReplicaSet being rolled. Without it a rolling update counts the OUTGOING pods
too, so the scheduler sees a skew that the rollout is in the middle of
resolving and places the new pods to correct it — the "respect topology spread
after rolling upgrade" problem KEP-3243 exists for. That KEP is beta and
enabled by default from v1.27 with stable targeted at v1.36; if a cluster has
the gate off the field is ignored and the constraint still spreads, just with
the older counting. A graceful degradation, so it is not version-gated.
*/}}
{{- define "ferroehr.topologySpreadConstraints" -}}
{{- if .Values.topologySpreadConstraints -}}
{{- toYaml .Values.topologySpreadConstraints -}}
{{- else -}}
- maxSkew: 1
  topologyKey: kubernetes.io/hostname
  whenUnsatisfiable: ScheduleAnyway
  matchLabelKeys:
    - pod-template-hash
  labelSelector:
    matchLabels:
      {{- include "ferroehr.selectorLabels" . | nindent 6 }}
{{- end }}
{{- end }}

{{/*
The viewer's resource name: the release fullname plus a suffix, so the
viewer's objects never collide with the server's and are obvious in `kubectl
get`.
*/}}
{{- define "ferroehr.viewerFullname" -}}
{{- printf "%s-viewer" (include "ferroehr.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Viewer labels.

The viewer carries its own `app.kubernetes.io/name` rather than the server's
name plus a `component`. That is the documented convention — the recommended-
labels example gives a WordPress chart's MySQL workload `name: mysql`,
`component: database`, `part-of: wordpress`
(https://kubernetes.io/docs/concepts/overview/working-with-objects/common-labels/)
— and here it is load-bearing, not cosmetic.

A Service selector is a SUBSET match. While the viewer's pods carried the
server's `name` and `instance` plus an extra `component`, they matched the
server's own Service and PodDisruptionBudget, whose selectors are exactly that
pair. Because the viewer's container port is also named `http`, the Service's
`targetPort: http` resolved to 3000 on those pods, so a share of openEHR API
requests were answered by the viewer — and the PDB counted three pods
where it guards two, inflating `disruptionsAllowed` enough for a drain to evict
both server replicas at once. Adding `component` to the SERVER's selectors
instead would have fixed the same overlap, but a Service applied before its
Deployment selects zero pods until the new ReplicaSet is Ready: a brief total
outage on a clinical API at every upgrade.
*/}}
{{- define "ferroehr.viewerLabels" -}}
helm.sh/chart: {{ include "ferroehr.chart" . }}
{{ include "ferroehr.viewerSelectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: ferroehr
app.kubernetes.io/component: viewer
{{- end }}

{{- define "ferroehr.viewerSelectorLabels" -}}
app.kubernetes.io/name: {{ printf "%s-viewer" (include "ferroehr.name" .) | trunc 63 | trimSuffix "-" }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
The migration hook pod's labels, and its own `app.kubernetes.io/name`.

Same reason the viewer carries one (see above): a Service selector is a SUBSET
match, so a pod labelled with the server's selector pair is selected by the
server's Service and PodDisruptionBudget for as long as it exists — and this
pod exists during every install and upgrade, which is exactly when a drain or
a rollout is reading those objects. The migration pod exposes no port named
`http`, so the Service has no endpoint to route to it today; the PDB match is
real, and the port is a property of this pod rather than a guarantee about the
next one. Giving the hook its own name takes both out of scope rather than
relying on that.
*/}}
{{- define "ferroehr.migrationLabels" -}}
helm.sh/chart: {{ include "ferroehr.chart" . }}
{{ include "ferroehr.migrationSelectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: ferroehr
app.kubernetes.io/component: migration
{{- end }}

{{- define "ferroehr.migrationSelectorLabels" -}}
app.kubernetes.io/name: {{ printf "%s-migration" (include "ferroehr.name" .) | trunc 63 | trimSuffix "-" }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
The viewer image reference — digest wins over tag, as for the server.
*/}}
{{- define "ferroehr.viewerImage" -}}
{{- if .Values.viewer.image.digest }}
{{- $digest := .Values.viewer.image.digest }}
{{- if not (hasPrefix "sha256:" $digest) }}{{- $digest = printf "sha256:%s" $digest }}{{- end }}
{{- printf "%s@%s" .Values.viewer.image.repository $digest }}
{{- else }}
{{- printf "%s:%s" .Values.viewer.image.repository (.Values.viewer.image.tag | default .Chart.AppVersion) }}
{{- end }}
{{- end }}

{{/*
A backup CronJob's resource name: the release fullname, `-backup-`, and the
domain it dumps.

Truncated to 52, not 63: the CronJob controller appends 11 characters to build
each Job's name and a Job name may not exceed 63
(https://kubernetes.io/docs/concepts/workloads/controllers/cron-jobs/).

Call with (dict "root" $ "domain" "clinical").
*/}}
{{- define "ferroehr.backupFullname" -}}
{{- printf "%s-backup-%s" (include "ferroehr.fullname" .root) .domain | trunc 52 | trimSuffix "-" }}
{{- end }}

{{/*
Labels for a backup CronJob and its pods.

Each domain carries its OWN `app.kubernetes.io/name` rather than the server's
name plus a component, for the reason the viewer's labels carry: a Service or
PodDisruptionBudget selector is a SUBSET match, so a dump pod labelled with the
server's name would be selected by the server's Service while it runs
(https://kubernetes.io/docs/concepts/overview/working-with-objects/common-labels/).
*/}}
{{- define "ferroehr.backupLabels" -}}
helm.sh/chart: {{ include "ferroehr.chart" .root }}
{{ include "ferroehr.backupSelectorLabels" . }}
{{- if .root.Chart.AppVersion }}
app.kubernetes.io/version: {{ .root.Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .root.Release.Service }}
app.kubernetes.io/part-of: ferroehr
app.kubernetes.io/component: backup
{{- end }}

{{- define "ferroehr.backupSelectorLabels" -}}
app.kubernetes.io/name: {{ printf "%s-backup-%s" (include "ferroehr.name" .root) .domain | trunc 63 | trimSuffix "-" }}
app.kubernetes.io/instance: {{ .root.Release.Name }}
{{- end }}

{{/*
The backup image reference — digest wins over tag, as for the server.
*/}}
{{- define "ferroehr.backupImage" -}}
{{- if .Values.backup.image.digest }}
{{- $digest := .Values.backup.image.digest }}
{{- if not (hasPrefix "sha256:" $digest) }}{{- $digest = printf "sha256:%s" $digest }}{{- end }}
{{- printf "%s@%s" .Values.backup.image.repository $digest }}
{{- else }}
{{- printf "%s:%s" .Values.backup.image.repository (.Values.backup.image.tag | default .Chart.AppVersion) }}
{{- end }}
{{- end }}

{{/*
The fixed path a dump is written to. A path, not a value: the claim behind it is
the operator's choice, the location inside the container is not.
*/}}
{{- define "ferroehr.backupMountPath" -}}
/backup
{{- end }}

{{/*
The Secret a backup domain's DSN comes from, and the key inside it.

Looked up by domain name under `backup`, so a new domain is a values block and
a table entry in backup-cronjob.yaml rather than another branch here. Whichever
Secret it is, the key is mounted as `db.url` and only that PATH reaches the
container, so the command is identical for every domain and only the credential
differs.

Call with (dict "root" $ "domain" "clinical").

The backup DSN is the domain's OWN backup Secret, never the pool's credential.
Each domain's runtime role is revoked from the other domains, so a dump taken
through it would be silently partial. The dump needs a read-only role on its own
domain, which is a different credential from the one the server serves with.
*/ -}}
{{- define "ferroehr.backupDsnSecret" -}}
{{ (index .root.Values.backup .domain).existingSecret }}
{{- end }}

{{- define "ferroehr.backupDsnSecretKey" -}}
{{ (index .root.Values.backup .domain).existingSecretKey }}
{{- end }}

{{/*
The terminology workload's resource name: the release fullname plus a suffix,
so FerroTERM's objects never collide with the CDR's.
*/}}
{{- define "ferroehr.terminologyFullname" -}}
{{- printf "%s-terminology" (include "ferroehr.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Terminology labels.

FerroTERM carries its OWN `app.kubernetes.io/name` rather than the CDR's name
plus a `component`, for the reason the viewer's labels carry (see above): a
Service or PodDisruptionBudget selector is a SUBSET match, so a pod labelled
with the server's selector pair is selected by the server's Service — and this
container also listens on 8080, which is what the CDR's `targetPort: http`
resolves to
(https://kubernetes.io/docs/concepts/overview/working-with-objects/common-labels/).
*/}}
{{- define "ferroehr.terminologyLabels" -}}
helm.sh/chart: {{ include "ferroehr.chart" . }}
{{ include "ferroehr.terminologySelectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: ferroehr
app.kubernetes.io/component: terminology
{{- end }}

{{- define "ferroehr.terminologySelectorLabels" -}}
app.kubernetes.io/name: {{ printf "%s-terminology" (include "ferroehr.name" .) | trunc 63 | trimSuffix "-" }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
The FerroTERM release this chart is pinned to, and the ONE place that version
is written.

A separate product on its own release line, so it does NOT fall back to
`.Chart.AppVersion` the way the viewer and the backup image do: those are built
from this repository at the same version, and FerroTERM is not. Three sites
read this one string — the `terminology.image.tag` default below, the
tag-versus-digest refusal beside it, and scripts/checks/chart-appversion.sh,
which holds the `artifacthub.io/images` entry in Chart.yaml to it. Bumping
FerroTERM is this line plus `terminology.image.digest` in values.yaml; the
annotation is then checked against both rather than maintained a third time.
*/}}
{{- define "ferroehr.terminologyPinnedVersion" -}}
0.8.6
{{- end }}

{{/*
The terminology image reference — digest wins over tag, as for the server.

Unlike the server's, this chart ships a DEFAULT digest, so the tag is inert out
of the box: a `--set terminology.image.tag=…` alone changes the values file and
not the deployed image. That is refused rather than rendered, because the two
keys then disagree about which FerroTERM is running and only the digest is
telling the truth.
*/}}
{{- define "ferroehr.terminologyImage" -}}
{{- $pinned := include "ferroehr.terminologyPinnedVersion" . }}
{{- if and .Values.terminology.image.digest .Values.terminology.image.tag (ne .Values.terminology.image.tag $pinned) }}
{{- fail (printf "terminology.image.tag=%s is set while terminology.image.digest is non-empty, and a digest wins over a tag here: the render would deploy the digest and ignore the tag entirely. Set terminology.image.digest=\"\" to deploy tag %s, or set terminology.image.digest to that tag's own digest. The chart pins FerroTERM %s by digest by default, which is the pairing this chart was validated against." .Values.terminology.image.tag .Values.terminology.image.tag $pinned) }}
{{- end }}
{{- if .Values.terminology.image.digest }}
{{- $digest := .Values.terminology.image.digest }}
{{- if not (hasPrefix "sha256:" $digest) }}{{- $digest = printf "sha256:%s" $digest }}{{- end }}
{{- printf "%s@%s" .Values.terminology.image.repository $digest }}
{{- else }}
{{- printf "%s:%s" .Values.terminology.image.repository (.Values.terminology.image.tag | default $pinned) }}
{{- end }}
{{- end }}

{{/*
FerroTERM's topology spread: the CDR's default, over FerroTERM's own pods.

Identical reasoning to `ferroehr.topologySpreadConstraints` above, including the
`ScheduleAnyway` preference and the `matchLabelKeys: [pod-template-hash]` scope
— what differs is the `labelSelector`, which must name THIS workload's pods.
Rendered unconditionally, like the CDR's: a replica count is an operator's
runtime decision, and a spread policy that appears only above some threshold is
a policy nobody can state.
*/}}
{{- define "ferroehr.terminologyTopologySpreadConstraints" -}}
{{- if .Values.terminology.topologySpreadConstraints -}}
{{- toYaml .Values.terminology.topologySpreadConstraints -}}
{{- else -}}
- maxSkew: 1
  topologyKey: kubernetes.io/hostname
  whenUnsatisfiable: ScheduleAnyway
  matchLabelKeys:
    - pod-template-hash
  labelSelector:
    matchLabels:
      {{- include "ferroehr.terminologySelectorLabels" . | nindent 6 }}
{{- end }}
{{- end }}

{{/*
The ConfigMap holding the shaped code systems FerroTERM serves out of the box:
the chart's own, unless the operator named one of theirs.
*/}}
{{- define "ferroehr.terminologyCodeSystemsConfigMap" -}}
{{- if .Values.terminology.codeSystems.existingConfigMap }}
{{- .Values.terminology.codeSystems.existingConfigMap }}
{{- else }}
{{- printf "%s-codesystems" (include "ferroehr.terminologyFullname" .) }}
{{- end }}
{{- end }}

{{/*
The code systems FerroTERM loads: the mounted directory and, while FerroBRIDGE
runs, the HL7 version 2 tables and maps the FerroTERM image carries, which
FerroBRIDGE translates with (https://ferroterm.eu/docs/operate/hl7v2.html).
*/}}
{{- define "ferroehr.terminologyCodeSystemPaths" -}}
{{- .Values.terminology.codeSystems.mountPath -}}
{{- if .Values.bridge.enabled -}},/usr/share/ferroterm/hl7v2{{- end -}}
{{- end }}

{{/*
The chart's own code-system files as ConfigMap data. FerroTERM refuses to start
on two resources with one id, and its HL7 version 2 directory carries the code
system of the care roles, so that file is left out while the directory is named.
*/}}
{{- define "ferroehr.terminologyCodeSystemFiles" -}}
{{- $files := dict -}}
{{- $bridge := .Values.bridge.enabled -}}
{{- range $path, $content := .Files.Glob "files/terminology/*.json" -}}
{{- if not (and $bridge (eq (base $path) "CodeSystem-v3-ParticipationType.json")) -}}
{{- $_ := set $files (base $path) (toString $content) -}}
{{- end -}}
{{- end -}}
{{- toYaml $files -}}
{{- end }}

{{/*
The FerroBRIDGE workload's resource name: the release fullname plus a suffix,
so its objects never collide with the CDR's and are obvious in `kubectl get`.
*/}}
{{- define "ferroehr.bridgeFullname" -}}
{{- printf "%s-bridge" (include "ferroehr.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
FerroBRIDGE labels.

Its OWN `app.kubernetes.io/name`, for the reason the viewer's and FerroTERM's
labels carry: a Service or PodDisruptionBudget selector is a SUBSET match, and
this container also listens on 8080, which is what the CDR's `targetPort: http`
resolves to
(https://kubernetes.io/docs/concepts/overview/working-with-objects/common-labels/).
*/}}
{{- define "ferroehr.bridgeLabels" -}}
helm.sh/chart: {{ include "ferroehr.chart" . }}
{{ include "ferroehr.bridgeSelectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: ferroehr
app.kubernetes.io/component: bridge
{{- end }}

{{- define "ferroehr.bridgeSelectorLabels" -}}
app.kubernetes.io/name: {{ printf "%s-bridge" (include "ferroehr.name" .) | trunc 63 | trimSuffix "-" }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
The FerroBRIDGE release this chart is pinned to, and the ONE place that version
is written.

A separate product on its own release line, like FerroTERM, so it never falls
back to `.Chart.AppVersion`. Three sites read this string: the
`bridge.image.tag` default below, the tag-versus-digest refusal beside it, and
scripts/checks/chart-appversion.sh, which holds the `artifacthub.io/images`
entry in Chart.yaml to it. Bumping FerroBRIDGE is this line plus
`bridge.image.digest` in values.yaml.
*/}}
{{- define "ferroehr.bridgePinnedVersion" -}}
0.0.49
{{- end }}

{{/*
A sibling product's usage report switch, "true" or "false": its own
usageReport.enabled when set, this chart's usageReport.enabled otherwise. Call
with (dict "values" <the sibling's values> "root" $).
*/}}
{{- define "ferroehr.siblingUsageReport" -}}
{{- $own := dig "usageReport" "enabled" "" .values -}}
{{- if kindIs "bool" $own -}}{{- $own -}}{{- else -}}{{- .root.Values.usageReport.enabled -}}{{- end -}}
{{- end }}

{{/*
Whether the FerroBRIDGE release this chart deploys reads `[usage_report]`: from
0.0.7 on. A release before it sends no report and refuses the unknown section.
A tag that is not a version (a branch build) is taken as current.
*/}}
{{- define "ferroehr.bridgeReadsUsageReport" -}}
{{- $version := .Values.bridge.image.tag | default (include "ferroehr.bridgePinnedVersion" .) -}}
{{- if or (not (regexMatch "^v?[0-9]+\\.[0-9]+\\.[0-9]+" $version)) (semverCompare ">=0.0.7-0" $version) -}}true{{- end -}}
{{- end }}

{{/*
The FerroBRIDGE image reference: digest wins over tag, and a tag other than the
pin is refused while the shipped digest is set, for the reason
`ferroehr.terminologyImage` gives.
*/}}
{{- define "ferroehr.bridgeImage" -}}
{{- $pinned := include "ferroehr.bridgePinnedVersion" . }}
{{- if and .Values.bridge.image.digest .Values.bridge.image.tag (ne .Values.bridge.image.tag $pinned) }}
{{- fail (printf "bridge.image.tag=%s is set while bridge.image.digest is non-empty, and a digest wins over a tag here: the render would deploy the digest and ignore the tag entirely. Set bridge.image.digest=\"\" to deploy tag %s, or set bridge.image.digest to that tag's own digest. The chart pins FerroBRIDGE %s by digest by default." .Values.bridge.image.tag .Values.bridge.image.tag $pinned) }}
{{- end }}
{{- if .Values.bridge.image.digest }}
{{- $digest := .Values.bridge.image.digest }}
{{- if not (hasPrefix "sha256:" $digest) }}{{- $digest = printf "sha256:%s" $digest }}{{- end }}
{{- printf "%s@%s" .Values.bridge.image.repository $digest }}
{{- else }}
{{- printf "%s:%s" .Values.bridge.image.repository (.Values.bridge.image.tag | default $pinned) }}
{{- end }}
{{- end }}

{{/*
FerroBRIDGE's topology spread: the CDR's default over FerroBRIDGE's own pods,
for the reasons `ferroehr.topologySpreadConstraints` states.
*/}}
{{- define "ferroehr.bridgeTopologySpreadConstraints" -}}
{{- if .Values.bridge.topologySpreadConstraints -}}
{{- toYaml .Values.bridge.topologySpreadConstraints -}}
{{- else -}}
- maxSkew: 1
  topologyKey: kubernetes.io/hostname
  whenUnsatisfiable: ScheduleAnyway
  matchLabelKeys:
    - pod-template-hash
  labelSelector:
    matchLabels:
      {{- include "ferroehr.bridgeSelectorLabels" . | nindent 6 }}
{{- end }}
{{- end }}

{{/*
Where FerroBRIDGE's rendered config.toml, its CDR credential and its mapping
files are mounted. Three sibling directories, never one nested in another: a
ConfigMap or Secret volume is read-only, so the kubelet cannot create a mount
point inside it.
*/}}
{{- define "ferroehr.bridgeConfigDir" -}}
/etc/ferrobridge/config
{{- end }}

{{- define "ferroehr.bridgeSecretDir" -}}
/etc/ferrobridge/secrets/cdr
{{- end }}

{{- define "ferroehr.bridgeHl7v2TlsDir" -}}
/etc/ferrobridge/secrets/hl7v2-tls
{{- end }}

{{- /* The Service of the HL7 v2 listener, apart from FerroBRIDGE's HTTP one. */}}
{{- define "ferroehr.bridgeHl7v2Fullname" -}}
{{- printf "%s-hl7v2" (include "ferroehr.bridgeFullname" . | trunc 57 | trimSuffix "-") }}
{{- end }}

{{- define "ferroehr.bridgeMappingsDir" -}}
/etc/ferrobridge/mappings
{{- end }}

{{/*
FerroBRIDGE's state store: "true" when bridge.state names a DSN, the Secret
that holds it and the one that holds its keys, and where each is mounted. No
specification governs this: FerroEHR's own design.
*/}}
{{- define "ferroehr.bridgeState" -}}
{{- if or .Values.bridge.state.existingSecret .Values.bridge.state.url -}}true{{- end -}}
{{- end }}

{{- define "ferroehr.bridgeStateSecret" -}}
{{- .Values.bridge.state.existingSecret | default (printf "%s-state" (include "ferroehr.bridgeFullname" .)) -}}
{{- end }}

{{- define "ferroehr.bridgeStateSecretKey" -}}
{{- ternary .Values.bridge.state.existingSecretKey "url" (ne .Values.bridge.state.existingSecret "") -}}
{{- end }}

{{- define "ferroehr.bridgeSealSecret" -}}
{{- .Values.bridge.state.seal.existingSecret | default (printf "%s-state-seal" (include "ferroehr.bridgeFullname" .)) -}}
{{- end }}

{{- define "ferroehr.bridgeStateDir" -}}
/etc/ferrobridge/secrets/state
{{- end }}

{{- define "ferroehr.bridgeSealDir" -}}
/etc/ferrobridge/secrets/state-seal
{{- end }}

{{- define "ferroehr.bridgeNumbersSecret" -}}
{{- .Values.bridge.state.numbers.existingSecret | default (printf "%s-state-numbers" (include "ferroehr.bridgeFullname" .)) -}}
{{- end }}

{{- define "ferroehr.bridgeNumbersDir" -}}
/etc/ferrobridge/secrets/state-numbers
{{- end }}

{{- define "ferroehr.bridgeStateCaDir" -}}
/etc/ferrobridge/state-ca
{{- end }}

{{/*
"true" when the server's own listener speaks TLS (`config.server.tls` set, the
`[server.tls]` section of ferroehr.toml), else empty.
*/}}
{{- define "ferroehr.serverTls" -}}
{{- if not (empty (dig "server" "tls" dict (.Values.config | default dict))) }}true{{ end }}
{{- end }}

{{/*
The in-cluster origin of the release's own CDR (scheme, Service and port): the
one address every in-chart client builds on, the viewer, FerroBRIDGE and the
ServiceMonitor scrape alike. The scheme follows the server's own listener,
because a client speaking plain HTTP to a TLS listener fails every call.
*/}}
{{- define "ferroehr.cdrOrigin" -}}
{{- printf "%s://%s:%v" (ternary "https" "http" (eq (include "ferroehr.serverTls" .) "true")) (include "ferroehr.fullname" .) .Values.service.port }}
{{- end }}

{{/*
The in-cluster ITS-REST root of the release's own CDR, as FerroBRIDGE's
`[cdr.endpoint] url` names it: the origin plus the REST base path, which is the server's
own default when config.api.base_path is unset.
*/}}
{{- define "ferroehr.cdrRestUrl" -}}
{{- printf "%s%s" (include "ferroehr.cdrOrigin" .) (dig "api" "base_path" "/ferroehr/rest/openehr/v1" (.Values.config | default dict)) }}
{{- end }}

{{/*
The in-cluster product root of the release's own CDR, as the viewer's `[cdr]
base_url` names it: the REST base path less its `openehr/v1`, which the viewer
adds for ITS-REST beside the CDR's `status` route.
*/}}
{{- define "ferroehr.viewerCdrUrl" -}}
{{- $basePath := dig "api" "base_path" "/ferroehr/rest/openehr/v1" (.Values.config | default dict) | trimSuffix "/" }}
{{- if not (hasSuffix "/openehr/v1" $basePath) }}
{{- fail (printf "viewer.enabled is set and config.api.base_path is %q: the viewer reaches ITS-REST at its product root plus `openehr/v1`, so the base path must end in `/openehr/v1`." $basePath) }}
{{- end }}
{{- printf "%s%s/" (include "ferroehr.cdrOrigin" .) (trimSuffix "openehr/v1" $basePath | trimSuffix "/") }}
{{- end }}

{{/*
The same product root as a browser reaches it, as the viewer's `[cdr]
public_base_url` names it: on config.server.public_base_url, and empty without
one.
*/}}
{{- define "ferroehr.viewerCdrPublicUrl" -}}
{{- with dig "server" "public_base_url" "" (.Values.config | default dict) }}
{{- $basePath := dig "api" "base_path" "/ferroehr/rest/openehr/v1" $.Values.config | trimSuffix "/" }}
{{- printf "%s%s/" (trimSuffix "/" .) (trimSuffix "/openehr/v1" $basePath) }}
{{- end }}
{{- end }}

{{/*
The in-cluster root of the release's own CDR management surface, its base path
included, as the viewer's `[cdr] management_base_url` names it. On the API port
it is on the CDR origin; on its own port (config.management.listen) the Service
publishes that port and the listener serves plain HTTP whatever
config.server.tls says, so the scheme there is always http.
*/}}
{{- define "ferroehr.cdrManagementUrl" -}}
{{- $basePath := .Values.config.management.base_path | trimSuffix "/" }}
{{- with include "ferroehr.managementOwnPort" . }}
{{- printf "http://%s:%v%s/" (include "ferroehr.fullname" $) . $basePath }}
{{- else }}
{{- printf "%s%s/" (include "ferroehr.cdrOrigin" .) $basePath }}
{{- end }}
{{- end }}

{{/*
Refuse a journal of withdrawals the server could not open: without the key it
is sealed with, without the days its lines are kept, or on a volume that two
pods cannot mount while the values ask for two. The chart cannot read the access
mode of a claim, so the site states that the volume is shared. No openEHR spec governs
the journal: our own design (#8361).
*/}}
{{- define "ferroehr.recoveryRequired" -}}
{{- if not .Values.recovery.keyExistingSecret -}}
{{- fail "recovery.journalExistingClaim is set and recovery.keyExistingSecret is empty: name the Secret holding the key the journal is sealed with, 32 random bytes in base64 (openssl rand -base64 32)." -}}
{{- end -}}
{{- $recovery := .Values.config.recovery | default dict -}}
{{- if not $recovery.keep_days -}}
{{- fail "recovery.journalExistingClaim is set and config.recovery.keep_days is not: say how many days your oldest backup is kept, since a line of the journal goes when it is older." -}}
{{- end -}}
{{- if and (not .Values.recovery.journalShared) (or .Values.autoscaling.enabled (gt (int .Values.replicaCount) 1) (ne (.Values.strategy.type | default "RollingUpdate") "Recreate")) -}}
{{- fail "recovery.journalExistingClaim is mounted by more than one pod, of several replicas or during a rolling update. When its volume can be, its access mode is ReadWriteMany: say so with recovery.journalShared=true. Else run one pod at a time: replicaCount=1, autoscaling.enabled=false, strategy.type=Recreate and strategy.rollingUpdate=null." -}}
{{- end -}}
{{- end }}

{{/*
Where an in-chart client finds the CA that signed the server's own
certificate, mounted from service.tls.caExistingSecret.
*/}}
{{- define "ferroehr.cdrCaDir" -}}
/etc/ferroehr-cdr-ca
{{- end }}

{{/*
Refuse a TLS listener that an in-chart client would call with no CA to check
its certificate against. Takes a dict: `root` (the chart context) and `client`
(who calls). The certificate names the in-cluster Service, which no public CA
issues, so the image's system roots cannot vouch for it.
*/}}
{{- define "ferroehr.cdrTrustRequired" -}}
{{- if and (eq (include "ferroehr.serverTls" .root) "true") (not .root.Values.service.tls.caExistingSecret) -}}
{{- fail (printf "config.server.tls is set while %s calls the CDR in-cluster, and service.tls.caExistingSecret is empty: name the Secret holding the CA that signed the server's certificate (a cert-manager Certificate's Secret carries it under `ca.crt`, the default service.tls.caExistingSecretKey). The in-chart clients call https://%s:%v, so the certificate carries that Service name as a DNS SAN, which no public CA issues." .client (include "ferroehr.fullname" .root) .root.Values.service.port) -}}
{{- end -}}
{{- end }}

{{/*
The trust an in-chart client places in the server's own TLS listener, as an
env entry, a volume mount and a volume, each included only while that listener
speaks TLS. The viewer mounts the volume and names the CA file in the
`[cdr.tls]` key service.tls.caRevocation names. FerroBRIDGE verifies through
rustls-platform-verifier, which on Linux loads its roots with
rustls-native-certs, and that crate reads ONLY the named directories once
SSL_CERT_DIR is set
(https://docs.rs/rustls-native-certs/0.8.4/rustls_native_certs/fn.load_native_certs.html).
So the image's system directory stays listed beside the mounted CA, for its
other HTTPS peers that verify through the same platform verifier.
*/}}
{{- define "ferroehr.cdrTrustEnv" -}}
- name: SSL_CERT_DIR
  value: {{ printf "/etc/ssl/certs:%s" (include "ferroehr.cdrCaDir" .) | quote }}
{{- end }}

{{- define "ferroehr.cdrTrustVolumeMount" -}}
- name: cdr-ca
  mountPath: {{ include "ferroehr.cdrCaDir" . }}
  readOnly: true
{{- end }}

{{- define "ferroehr.cdrTrustVolume" -}}
- name: cdr-ca
  secret:
    secretName: {{ .Values.service.tls.caExistingSecret }}
    items:
      - key: {{ .Values.service.tls.caExistingSecretKey }}
        path: ca.crt
{{- end }}

{{/*
FerroBRIDGE's config.toml: `bridge.config` with the sections the chart owns
injected — `[cdr.endpoint]` at the release's CDR Service with its credential read from a
mounted file, `[terminology]` at the release's FerroTERM when that runs, and
`[mappings] directory` when the chart mounts the mapping files. A value of the
operator's that the injection would overwrite is refused rather than silently
replaced, and so is a secret-shaped key: this file is a ConfigMap. No openEHR
spec governs this; FerroBRIDGE's own configuration reference defines the keys.
*/}}
{{- /*
FerroBRIDGE reaches the CDR as a machine: a client credentials token
(RFC 6749 §4.4) of an issuer this release's CDR trusts. A Basic credential is
a person's and holds no `system/` scope, so the chart offers no Basic machine
user. Refused here: no client, and an issuer no table of the CDR's
config.auth.issuer names, or one of kind `federation`.
*/}}
{{- define "ferroehr.bridgeCdrClient" -}}
{{- $oauth := .Values.bridge.cdr.oauth -}}
{{- if not (and $oauth.issuer $oauth.clientId) -}}
{{- fail "bridge.enabled=true without bridge.cdr.oauth.issuer and bridge.cdr.oauth.clientId: FerroBRIDGE reaches the CDR under a client credentials token (RFC 6749 §4.4) of an issuer the CDR trusts. Name that issuer and FerroBRIDGE's client at it; a Basic user is a person and holds no system/ scope." -}}
{{- end -}}
{{- $trusted := false -}}
{{- range $issuer := (.Values.config.auth.issuer | default list) -}}
{{- if and (kindIs "map" $issuer) (eq (toString $issuer.issuer) (toString $oauth.issuer)) (ne (toString $issuer.kind) "federation") -}}{{- $trusted = true -}}{{- end -}}
{{- end -}}
{{- if not $trusted -}}
{{- fail (printf "bridge.cdr.oauth.issuer %s is not an issuer of config.auth.issuer, so the CDR would refuse every token FerroBRIDGE presents. Add it there with the audience its tokens carry." (toString $oauth.issuer)) -}}
{{- end -}}
{{- end }}

{{- define "ferroehr.bridgeConfigToml" -}}
{{- $config := deepCopy (.Values.bridge.config | default dict) -}}
{{- $findings := include "ferroehr.bridgeSecretScan" (dict "node" $config "path" "") | trim -}}
{{- $leaks := list -}}
{{- range $finding := splitList "\n" $findings -}}
{{- if $finding -}}
{{- $leaks = append $leaks (printf "bridge.config.%s" $finding) -}}
{{- end -}}
{{- end -}}
{{- if dig "cdm" "url" "" $config -}}
{{- $leaks = append $leaks "bridge.config.cdm.url" -}}
{{- end -}}
{{- if dig "state" "url" "" $config -}}
{{- $leaks = append $leaks "bridge.config.state.url" -}}
{{- end -}}
{{- if $leaks -}}
{{- fail (printf "refusing to render a secret into FerroBRIDGE's ConfigMap: %s. A ConfigMap is not a sensitive object (it is readable with namespace read and not covered by Secret encryption at rest), so set the key's `_file` sibling instead and mount the file from a Secret with bridge.extraVolumes and bridge.extraVolumeMounts. The CDR client secret itself comes from bridge.cdr.existingSecret." (join ", " $leaks)) -}}
{{- end -}}
{{- $owned := list -}}
{{- $cdr := dig "cdr" (dict) $config -}}
{{- if hasKey $cdr "endpoint" -}}{{- $owned = append $owned "bridge.config.cdr.endpoint (the chart points [cdr.endpoint] at this release's CDR Service, under the OAuth client of bridge.cdr.oauth)" -}}{{- end -}}
{{- if and $.Values.terminology.enabled (hasKey $config "terminology") -}}
{{- $owned = append $owned "bridge.config.terminology (terminology.enabled=true points [terminology] at this release's FerroTERM; set terminology.enabled=false to name another server)" -}}
{{- end -}}
{{- if and $.Values.bridge.mappings.existingConfigMap (hasKey (dig "mappings" (dict) $config) "directory") -}}
{{- $owned = append $owned "bridge.config.mappings.directory (bridge.mappings.existingConfigMap mounts the mapping files and names their directory)" -}}
{{- end -}}
{{- if hasKey (dig "server" (dict) $config) "listen" -}}
{{- $owned = append $owned "bridge.config.server.listen (the image listens on 0.0.0.0:8080, which the Service, the probes and the NetworkPolicy name)" -}}
{{- end -}}
{{- range $key := list "enabled" "listen" "tls" "plain" -}}
{{- if hasKey (dig "hl7v2" (dict) $config) $key -}}{{- $owned = append $owned (printf "bridge.config.hl7v2.%s (bridge.hl7v2 writes the listener together with its port, its Service and its NetworkPolicy rule)" $key) -}}{{- end -}}
{{- end -}}
{{- $stateConfig := dig "state" (dict) $config -}}
{{- range $key := list "url_file" "seal" "numbers" -}}
{{- if hasKey $stateConfig $key -}}{{- $owned = append $owned (printf "bridge.config.state.%s (bridge.state writes the store's DSN and keys)" $key) -}}{{- end -}}
{{- end -}}
{{- $facade := dig "facade" (dict) $config -}}
{{- $facadeOn := eq (toString (dig "enabled" false $facade)) "true" -}}
{{- $identity := dig "identity_source" (dict) $config -}}
{{- if and $facadeOn $.Values.ferropix.enabled (hasKey (dig "endpoint" (dict) $identity) "url") -}}
{{- $owned = append $owned "bridge.config.identity_source.endpoint.url (ferropix.enabled=true points [identity_source] at this release's FerroPIX; set ferropix.enabled=false to name another PIXm Manager)" -}}
{{- end -}}
{{- $readsReport := include "ferroehr.bridgeReadsUsageReport" $ -}}
{{- if $readsReport -}}
{{- range $key := list "enabled" "deployment" -}}
{{- if hasKey (dig "usage_report" (dict) $config) $key -}}{{- $owned = append $owned (printf "bridge.config.usage_report.%s (the chart writes it from bridge.usageReport.enabled, or usageReport.enabled when that is empty, and the deployment helm)" $key) -}}{{- end -}}
{{- end -}}
{{- end -}}
{{- /* FerroBRIDGE 0.0.37 reads the FHIR packages from [facade] and refuses to
       start on the key they had under [facade.summary]. */ -}}
{{- if hasKey (dig "summary" (dict) $facade) "packages" -}}
{{- fail "bridge.config.facade.summary.packages is a key FerroBRIDGE refuses to start on: the FHIR packages the facade validates over are named at bridge.config.facade.packages. Move the value there." -}}
{{- end -}}
{{- if $owned -}}
{{- fail (printf "bridge.config sets a key the chart already writes into FerroBRIDGE's config.toml, and an injection that overwrites cannot be told apart from one that agrees: %s. Drop the key." (join "; " $owned)) -}}
{{- end -}}
{{- /* The HL7 v2 listener writes through the facade and translates every
       table value on the terminology server, so FerroBRIDGE refuses to start
       on `[hl7v2] enabled` without either
       (https://ferrobridge.eu/docs/operate/hl7v2-face.html#turning-it-on). */ -}}
{{- if $.Values.bridge.hl7v2.enabled -}}
{{- $missing := list -}}
{{- if not $facadeOn -}}{{- $missing = append $missing "bridge.config.facade.enabled=true" -}}{{- end -}}
{{- if not (or $.Values.terminology.enabled (hasKey $config "terminology")) -}}{{- $missing = append $missing "terminology.enabled=true, or bridge.config.terminology for a server of your own" -}}{{- end -}}
{{- if $missing -}}
{{- fail (printf "bridge.hl7v2.enabled=true needs FerroBRIDGE's FHIR facade, which its messages are written through, and a terminology server, which translates every HL7 table value: set %s." (join "; " $missing)) -}}
{{- end -}}
{{- $hl7v2 := deepCopy (dig "hl7v2" (dict) $config) -}}
{{- $_ := set $hl7v2 "enabled" true -}}
{{- if $.Values.bridge.hl7v2.tls.existingSecret -}}
{{- $dir := include "ferroehr.bridgeHl7v2TlsDir" $ -}}
{{- $_ := set $hl7v2 "listen" "0.0.0.0:2575" -}}
{{- $_ := set $hl7v2 "tls" (dict "certificate_file" (printf "%s/tls.crt" $dir) "key_file" (printf "%s/tls.key" $dir) "client_ca_file" (printf "%s/ca.crt" $dir) "min_version" $.Values.bridge.hl7v2.tls.minVersion) -}}
{{- else -}}
{{- $_ := set $hl7v2 "plain" (dict "bind" "0.0.0.0:2575") -}}
{{- end -}}
{{- $_ := set $config "hl7v2" $hl7v2 -}}
{{- end -}}
{{- /* The state store and the facade's two required tables, conditioned as
       FerroBRIDGE itself conditions them (its configuration reference:
       [state], [identity_source], [facade.custodian]). No specification
       governs the chart side: FerroEHR's own design. */ -}}
{{- $needsState := list -}}
{{- if $facadeOn -}}{{- $needsState = append $needsState "bridge.config.facade.enabled" -}}{{- end -}}
{{- if hasKey $config "inbound" -}}{{- $needsState = append $needsState "bridge.config.inbound" -}}{{- end -}}
{{- if eq (toString (dig "operator" "enabled" false $config)) "true" -}}{{- $needsState = append $needsState "bridge.config.operator.enabled" -}}{{- end -}}
{{- if include "ferroehr.bridgeState" $ -}}
{{- $state := deepCopy $stateConfig -}}
{{- $_ := set $state "url_file" (printf "%s/url" (include "ferroehr.bridgeStateDir" $)) -}}
{{- $keys := list -}}
{{- range $key := $.Values.bridge.state.seal.keys -}}
{{- $keys = append $keys (dict "id" $key.id "key_file" (printf "%s/%s" (include "ferroehr.bridgeSealDir" $) $key.secretKey)) -}}
{{- end -}}
{{- $_ := set $state "seal" (dict "lookup_key_file" (printf "%s/%s" (include "ferroehr.bridgeSealDir" $) $.Values.bridge.state.seal.lookupKeySecretKey) "keys" $keys) -}}
{{- /* A release that owns its seal keys owns this one too: `helm template`,
       which such a release is often rendered with, finds no earlier Secret and
       would write a new key each time. */ -}}
{{- if and $.Values.bridge.state.seal.existingSecret (not $.Values.bridge.state.numbers.existingSecret) -}}
{{- fail "bridge.state.seal.existingSecret names your own keys and bridge.state.numbers.existingSecret names none: FerroBRIDGE seals the patient number each composition came in under with a key of its own. Make it with `openssl rand -base64 32`, put it in a Secret under bridge.state.numbers.keys[].secretKey, name that Secret in bridge.state.numbers.existingSecret, and back it up with the database." -}}
{{- end -}}
{{- $numbers := list -}}
{{- range $key := $.Values.bridge.state.numbers.keys -}}
{{- $numbers = append $numbers (dict "id" $key.id "key_file" (printf "%s/%s" (include "ferroehr.bridgeNumbersDir" $) $key.secretKey)) -}}
{{- end -}}
{{- $_ := set $state "numbers" (dict "keys" $numbers) -}}
{{- $_ := set $config "state" $state -}}
{{- else if $needsState -}}
{{- fail (printf "%s needs FerroBRIDGE's state store and bridge.state names none: create a PostgreSQL 19 database and a role that owns it, put its DSN in a Secret, and name it in bridge.state.existingSecret (bridge.state.url only for a test)." (join ", " $needsState)) -}}
{{- else if $stateConfig -}}
{{- fail "bridge.config.state is set while bridge.state names no DSN: the chart writes [state] only from bridge.state.existingSecret (or bridge.state.url for a test), so name the store there." -}}
{{- end -}}
{{- if $facadeOn -}}
{{- $custodian := dig "custodian" (dict) $facade -}}
{{- $missing := list -}}
{{- range $key := list "name" "identifier_system" "identifier_value" -}}
{{- if not (get $custodian $key) -}}{{- $missing = append $missing (printf "bridge.config.facade.custodian.%s" $key) -}}{{- end -}}
{{- end -}}
{{- if $missing -}}
{{- fail (printf "bridge.config.facade.enabled=true needs [facade.custodian], the healthcare provider that holds the records behind this CDR and that every document FerroBRIDGE writes names: set %s." (join ", " $missing)) -}}
{{- end -}}
{{- $identity = deepCopy $identity -}}
{{- $endpoint := dig "endpoint" (dict) $identity -}}
{{- if $.Values.ferropix.enabled -}}
{{- $_ := set $endpoint "url" (include "ferropix.fhirBaseUrl" (dict "Values" $.Values.ferropix "Release" $.Release "Chart" (dict "Name" "ferropix"))) -}}
{{- else if not (get $endpoint "url") -}}
{{- fail "bridge.config.facade.enabled=true and ferropix.enabled=false leave FerroBRIDGE's [identity_source] without an endpoint: set bridge.config.identity_source.endpoint.url to the FHIR base of your PIXm Manager, or set ferropix.enabled=true to use this release's FerroPIX." -}}
{{- end -}}
{{- $_ := set $identity "endpoint" $endpoint -}}
{{- $missing = list -}}
{{- range $key := list "pseudonym_domain" "source_domains" -}}
{{- if not (get $identity $key) -}}{{- $missing = append $missing (printf "bridge.config.identity_source.%s" $key) -}}{{- end -}}
{{- end -}}
{{- if $missing -}}
{{- fail (printf "bridge.config.facade.enabled=true needs [identity_source], which keys every EHR by the patient's ITI-83 pseudonym: set %s (absolute URIs)." (join ", " $missing)) -}}
{{- end -}}
{{- $_ := set $config "identity_source" $identity -}}
{{- end -}}
{{- if not (hasKey $config "cdr") -}}{{- $_ := set $config "cdr" (dict) -}}{{- end -}}
{{- $cdr = get $config "cdr" -}}
{{- $endpoint := dict "url" (include "ferroehr.cdrRestUrl" $) -}}
{{- $oauth := dict "client_id" $.Values.bridge.cdr.oauth.clientId "client_secret_file" (printf "%s/client_secret" (include "ferroehr.bridgeSecretDir" $)) -}}
{{- if $.Values.bridge.cdr.oauth.tokenEndpoint -}}
{{- $_ := set $oauth "token_endpoint" $.Values.bridge.cdr.oauth.tokenEndpoint -}}
{{- else -}}
{{- $_ := set $oauth "issuer" $.Values.bridge.cdr.oauth.issuer -}}
{{- end -}}
{{- range $key, $value := dict "scope" $.Values.bridge.cdr.oauth.scope "audience" $.Values.bridge.cdr.oauth.audience "resource" $.Values.bridge.cdr.oauth.resource -}}
{{- if $value -}}{{- $_ := set $oauth $key $value -}}{{- end -}}
{{- end -}}
{{- $_ := set $endpoint "credentials" (dict "oauth" $oauth) -}}
{{- $_ := set $cdr "endpoint" $endpoint -}}
{{- if $.Values.terminology.enabled -}}
{{- $_ := set $config "terminology" (dict "endpoint" (dict "url" (printf "http://%s:%v/r4" (include "ferroehr.terminologyFullname" $) $.Values.terminology.service.port)) "wire_version" "r4") -}}
{{- end -}}
{{- if $readsReport -}}
{{- if not (hasKey $config "usage_report") -}}{{- $_ := set $config "usage_report" (dict) -}}{{- end -}}
{{- $_ := set (get $config "usage_report") "enabled" (eq (include "ferroehr.siblingUsageReport" (dict "values" $.Values.bridge "root" $)) "true") -}}
{{- $_ := set (get $config "usage_report") "deployment" "helm" -}}
{{- end -}}
{{- if $.Values.bridge.mappings.existingConfigMap -}}
{{- if not (hasKey $config "mappings") -}}{{- $_ := set $config "mappings" (dict) -}}{{- end -}}
{{- $_ := set (get $config "mappings") "directory" (include "ferroehr.bridgeMappingsDir" $) -}}
{{- end -}}
{{- include "ferroehr.integers" $config -}}
{{- toToml $config -}}
{{- end }}

{{/*
The secret-shaped LEAF keys of a `bridge.config` subtree, one dotted path per
line. Unlike `ferroehr.secretScan`, a map is always descended into rather than
judged by its name: FerroBRIDGE's `[cdr.endpoint.credentials]` and
`[terminology.endpoint.credentials]` are sections whose `user` is not a secret, and
whose `password` is.
*/}}
{{- define "ferroehr.bridgeSecretScan" -}}
{{- $path := .path -}}
{{- range $key, $value := .node -}}
{{- $child := ternary $key (printf "%s.%s" $path $key) (eq $path "") -}}
{{- if kindIs "map" $value -}}
{{- include "ferroehr.bridgeSecretScan" (dict "node" $value "path" $child) -}}
{{- else if and (not (kindIs "bool" $value)) (regexMatch (include "ferroehr.secretKeyPattern" $) $key) (not (regexMatch "(_file|_path|_dir)$" $key)) -}}
{{- printf "%s\n" $child -}}
{{- end -}}
{{- end -}}
{{- end }}

{{/*
Turn every whole-number float in a values subtree back into an integer, in
place. Helm decodes values through JSON, so `max_connections: 20` reaches a
template as float64 and `toToml` writes `20.0`; FerroEHR and FerroBRIDGE read
their integer keys strictly and refuse a float at boot. A number inside a list
is left as it is: neither server has a key that takes a list of integers.
*/}}
{{- define "ferroehr.integers" -}}
{{- $node := . -}}
{{- if kindIs "map" $node -}}
{{- range $key, $value := $node -}}
{{- if kindIs "float64" $value -}}
{{- if eq $value (float64 (int64 $value)) -}}{{- $_ := set $node $key (int64 $value) -}}{{- end -}}
{{- else if or (kindIs "map" $value) (kindIs "slice" $value) -}}
{{- include "ferroehr.integers" $value -}}
{{- end -}}
{{- end -}}
{{- else if kindIs "slice" $node -}}
{{- range $value := $node -}}
{{- if kindIs "map" $value -}}{{- include "ferroehr.integers" $value -}}{{- end -}}
{{- end -}}
{{- end -}}
{{- end }}

{{/*
The environment suffix of the outbound TLS key a mounted CA goes in, from its
`caRevocation` value: `required` is `trust_roots_file`, whose chains connect
only once a revocation check cleared them, and `none` is
`trust_roots_without_revocation_file`. The values schema admits only those two.
*/}}
{{- define "ferroehr.trustRootsKey" -}}
{{- if eq (toString .) "none" -}}
TRUST_ROOTS_WITHOUT_REVOCATION_FILE
{{- else -}}
TRUST_ROOTS_FILE
{{- end -}}
{{- end }}
