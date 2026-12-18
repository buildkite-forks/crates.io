# Trusted Publishing from Buildkite

> **Status:** Experimental and **off by default**. A registry operator must add
> `buildkite` to `TRUSTPUB_PROVIDERS` before crate owners can register steps or
> exchange tokens. Nothing in this guide implies that crates.io has enabled it.

Trusted Publishing lets a native Buildkite step exchange a short-lived Buildkite
OIDC token for a temporary, publish-only registry credential instead of storing
a long-lived API token in CI.

- [For crate owners](#for-crate-owners)
- [For registry operators](#for-registry-operators)

## For crate owners

### Prerequisites

- **An existing crate:** Publish the first version with a regular API token.
- **Individual ownership and verified email:** You must be an individual owner
  of the crate (GitHub team owners cannot manage Buildkite grants) with a
  verified email address.
- **A scoped API token for local setup:** Create a non-legacy API token scoped
  to the crate with the `trusted-publishing` permission. Keep it **outside CI**;
  legacy unscoped tokens are rejected.
- **An enabled registry:** Confirm the target registry has enabled `buildkite`,
  and note its HTTPS origin and `TRUSTPUB_AUDIENCE` value (which defaults to the
  registry's domain).

### What you are trusting

The registry authorizes a Buildkite OIDC token using **only three fields**:
`organization_id`, `pipeline_id`, and `step_key`. It ignores the JWT `sub`
claim, branch or tag names, ref protection, approval steps, and which pipeline
YAML file ran.

Because Buildkite supports dynamic pipeline uploads, **anyone who can run code
in the registered pipeline and upload a step with the registered `key` can mint
a publish credential**. Before registering:

- Use a **dedicated release pipeline** and keep untrusted pull requests out of
  it.
- Restrict who can edit the pipeline, trigger builds, upload steps, or access
  its agents. Both hosted and self-hosted agents running the release step must
  be trusted to handle the publish credential.
- Check multi-crate scope: each token exchange covers **all** crates registered
  with the same `(organization_id, pipeline_id, step_key)`. That is convenient
  for a single workspace release step, but use distinct step keys or pipelines
  if you want per-crate isolation.
- Note public version attribution: published versions publicly expose the
  Buildkite `build_id`, `job_id`, and reported `build_commit` (without
  organization or pipeline names, or the JWT `sub`), even for private pipelines.

### 1. Collect the Buildkite UUIDs and step key

Registration requires two immutable Buildkite UUIDs and one exact YAML step key:

- **`organization_id`:** Top-level `id` UUID from Buildkite's
  [Organization REST API](https://buildkite.com/docs/apis/rest-api/organizations)
  (`GET https://api.buildkite.com/v2/organizations/{org-slug}`).
- **`pipeline_id`:** Top-level `id` UUID from Buildkite's
  [Pipeline REST API](https://buildkite.com/docs/apis/rest-api/pipelines)
  (`GET https://api.buildkite.com/v2/organizations/{org-slug}/pipelines/{pipeline-slug}`).
- **`step_key`:** Exact, case-sensitive `key` on your Buildkite release step in
  pipeline YAML (1–100 ASCII letters, digits, hyphens, underscores, or colons).

Common mistakes to avoid:

- Do not use organization or pipeline slugs from Buildkite URLs, GraphQL
  `graphql_id` values, or nested `id` fields (such as creator or cluster IDs).
  Verify both UUIDs before registering.
- Define an explicit `key:` on the Buildkite step. A `label:` alone does not set
  `step_key`, and Buildkite reserves 36-character UUID-shaped keys (the registry
  rejects them).
- Renaming an organization or pipeline slug is safe. If you delete and recreate
  a pipeline, delete the old grant and register the new `pipeline_id`.

### 2. Register the release step via the API

Buildkite registration is currently API-only. The **Add** button on a crate's
Settings page only covers GitHub and GitLab, though registered Buildkite grants
appear in Settings for review and removal.

Run this **outside CI** with `OWNER_TOKEN` set to your crate-scoped
`trusted-publishing` token and `REGISTRY` set to the registry's HTTPS origin
(no trailing slash). Requires `curl` 7.82+ for `--json` and `--fail-with-body`.

```bash
REGISTRY=https://crates.example.com

printf 'Authorization: Bearer %s\n' "$OWNER_TOKEN" | curl --fail-with-body -sS -H @- \
  -A 'example-crate publisher setup' "$REGISTRY/api/v1/trusted_publishing/buildkite_configs" \
  --json '{"buildkite_config":{"crate":"example-crate",
    "organization_id":"0184990a-477b-4fa8-9968-496074483cee",
    "pipeline_id":"0184990a-4782-42b5-afc1-16715b10b8ff","step_key":"release"}}'
```

Passing the `Authorization` header through stdin (`-H @-`) keeps `$OWNER_TOKEN`
out of process arguments. The response returns the saved configuration,
including `buildkite_config.id`. Each crate can have up to five Buildkite
entries, and creating or deleting an entry emails all verified individual owners
of the crate.

### 3. Publish from a native Buildkite step

Run tests before releasing. Use a clean agent with Bash, `curl` 7.82+, `jq`,
stock Cargo, and a recent
[Buildkite agent](https://buildkite.com/docs/agent/cli/reference/oidc) with the
Job API available (used by `buildkite-agent redactor add`).

Keep the release script in a checked-in file to avoid variable interpolation
during pipeline upload, and set the registered `key` on the step:

```yaml
steps:
  - key: release
    command: bash .buildkite/publish.sh
```

For crates.io once enabled, `.buildkite/publish.sh` would be:

```bash
set +x
set -euo pipefail
endpoint=https://crates.io/api/v1/trusted_publishing/tokens
ua='Buildkite trusted publishing (example-crate)'
jwt=$(buildkite-agent oidc request-token --audience crates.io)
printf '%s' "$jwt" | buildkite-agent redactor add
token=$(printf '%s' "$jwt" | jq -Rs '{jwt: .}' |
  curl -fsS -A "$ua" --json @- "$endpoint" |
  jq -er '.token | select(type == "string" and length > 0)')
unset jwt
revoke() {
  printf 'Authorization: Bearer %s\n' "$token" |
    curl -fsS -A "$ua" -H @- -X DELETE "$endpoint" || echo 'Token revocation failed' >&2
}
trap revoke EXIT
printf '%s' "$token" | buildkite-agent redactor add
CARGO_REGISTRY_TOKEN="$token" cargo publish --registry crates-io
```

For an alternate registry configured in Cargo as `my-registry` (for example,
`https://crates.example.com` with `TRUSTPUB_AUDIENCE=crates.example.com`),
update those three registry-specific lines:

- `endpoint=https://crates.example.com/api/v1/trusted_publishing/tokens`
- `jwt=$(buildkite-agent oidc request-token --audience crates.example.com)`
- `CARGO_REGISTRIES_MY_REGISTRY_TOKEN="$token" cargo publish --registry my-registry`
  (Cargo uppercases the registry name and replaces hyphens with underscores)

Never give the CI job an owner token. Always request a fresh JWT on retry: each
JWT's `jti` is single-use.

### 4. Manage grants and require Trusted Publishing

You can review or remove Buildkite grants on the crate's Settings page, or use
the same crate-scoped `trusted-publishing` token via the API:

- **List grants:** `GET $REGISTRY/api/v1/trusted_publishing/buildkite_configs?crate=example-crate`
- **Remove a grant:** `DELETE $REGISTRY/api/v1/trusted_publishing/buildkite_configs/{id}`
  (using `buildkite_config.id` from creation or listing; returns `204`)

Removing a grant stops new token exchanges immediately, while already-issued
publish credentials remain valid until revoked or expired (up to 30 minutes).

Once a Buildkite publish succeeds, you can optionally enable **Require trusted
publishing for all new versions** in the crate's Settings page to reject
publishes made with regular API tokens.

### Troubleshooting

| Endpoint | Response | Likely cause and fix |
| --- | --- | --- |
| `POST /buildkite_configs` | `404 Not Found` | `buildkite` is not enabled in `TRUSTPUB_PROVIDERS` on this registry, or the crate has not been published yet. |
| `POST /buildkite_configs` | `403 Forbidden` | Token is legacy/unscoped, lacks `trusted-publishing`, is scoped to another crate, or your email is unverified. |
| `POST /buildkite_configs` | `400 Bad Request` | Caller is not an individual owner (team owners cannot manage grants), a UUID is malformed, or `step_key` is invalid or UUID-shaped. |
| `POST /buildkite_configs` | `409 Conflict` | The `(organization_id, pipeline_id, step_key)` tuple is already registered on this crate, or the crate already has 5 Buildkite grants. |
| `POST /tokens` | `400 Unsupported JWT issuer` | `buildkite` is not enabled in `TRUSTPUB_PROVIDERS`. |
| `POST /tokens` | `400 Failed to decode JWT` | `--audience` does not match `TRUSTPUB_AUDIENCE`, the JWT is outside its validity window, or the Buildkite step has no explicit `key:`. |
| `POST /tokens` | `400 No Trusted Publishing config found...` | Mismatch in `organization_id`, `pipeline_id` (such as after recreating a pipeline), or case-sensitive `step_key`. |
| `POST /tokens` | `400 JWT has already been used` | The same JWT (`jti`) was replayed; request a fresh JWT on retry. |
| `POST /tokens` | `500 Failed to load OIDC key set` | The registry could not reach Buildkite's OIDC discovery or JWKS endpoint within 5 seconds. |

## For registry operators

### Rollout order

Deploy in this exact order so neither version reads nor the crate Settings page
break:

1. **Apply the database migration**
   (`2026-12-18-120000-0000_add_trustpub_configs_buildkite`) to create
   `trustpub_configs_buildkite`.
2. **Deploy updated API servers and background workers** with `buildkite` still
   omitted from `TRUSTPUB_PROVIDERS`. Both API servers and background workers
   (including `SendPublishNotificationsJob`) read `versions.trustpub_data` and
   must understand `TrustpubData::Buildkite` before any Buildkite publish writes
   those rows. This deployment also adds the `GET` and `DELETE` endpoints for
   `/api/v1/trusted_publishing/buildkite_configs`.
3. **Deploy the updated frontend.** The crate Settings page fetches
   `GET /api/v1/trusted_publishing/buildkite_configs` for every crate even when
   `buildkite` is disabled; deploying the frontend before Step 2 breaks crate
   Settings site-wide.
4. **Enable Buildkite** by adding lowercase `buildkite` to the comma-separated
   `TRUSTPUB_PROVIDERS` list alongside existing providers (for example,
   `TRUSTPUB_PROVIDERS=github,gitlab,buildkite`).

### Configuration and network requirements

- **`TRUSTPUB_PROVIDERS`:** Replaces the active provider list; omitting existing
  providers such as `github` or `gitlab` disables them. Values are matched
  case-sensitively (`buildkite`).
- **`TRUSTPUB_AUDIENCE`:** Expected `aud` claim on incoming OIDC JWTs. Defaults
  to `DOMAIN_NAME` (which defaults to `crates.io`). Share this value with crate
  owners so they pass it to `buildkite-agent oidc request-token --audience`.
- **Outbound HTTPS to Buildkite:** API servers fetch JWKS on demand from
  `https://agent.buildkite.com/.well-known/openid-configuration` and its
  `jwks_uri` with a 5-second timeout and 60-second refresh cooldown. Ensure
  egress to `agent.buildkite.com` is permitted.

### Disabling and rollback

- **Disabling `buildkite`:** Removing `buildkite` from `TRUSTPUB_PROVIDERS`
  blocks new registrations (`404`) and token exchanges (`400`), while keeping
  `GET` and `DELETE` working in both the API and the crate Settings page so
  owners can review and remove existing grants.
- **In-flight tokens and `trustpub_only` crates:** Disabling the provider does
  not revoke already-issued publish tokens (they remain valid for up to 30
  minutes unless revoked). Crates with **Require trusted publishing for all new
  versions** enabled and no other configured provider cannot publish until their
  owners disable that setting or add another provider.
- **Binary rollback limit:** Do not roll API servers or background workers back
  to a build that predates `TrustpubData::Buildkite` once any version has been
  published via Buildkite. Older readers cannot decode those
  `versions.trustpub_data` rows, even after `buildkite` is removed from
  `TRUSTPUB_PROVIDERS`.
