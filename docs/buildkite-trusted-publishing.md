# Trusted Publishing from Buildkite

This experimental provider is **off by default**. These examples assume a registry
that has enabled it. They do not imply that crates.io has deployed it. Operators
can add `buildkite` to the comma-separated `TRUSTPUB_PROVIDERS` list. Removing it
blocks new registrations and exchanges. Owners can still list and delete entries.

Apply the migration and deploy readers that understand Buildkite version
attribution to every server and worker before enabling writes. Older readers
cannot decode those versions, even after the provider is turned off. Deploy
the list and delete endpoints before rolling out the updated crate Settings page.

## Register an existing crate

Publish the first version with a regular API token. Choose a dedicated release
pipeline. Anyone who can run code in the registered step can publish, including
by dynamically uploading that step. Restrict pipeline edits, uploads, triggers,
and agent access. Keep untrusted pull requests out of this pipeline. A step key
doesn't prove approval, a protected ref, or which workflow file ran. Both hosted
and self-hosted agents must be trusted to handle the credential.

Copy the `id` fields from the Buildkite REST API responses for the
[organization](https://buildkite.com/docs/apis/rest-api/organizations) and
[pipeline](https://buildkite.com/docs/apis/rest-api/pipelines). Verify both UUIDs
before registering. Renaming is safe; after recreating a pipeline, delete the old
entry and register the new UUID. Use the exact, case-sensitive step `key` (1–100
ASCII letters, digits, underscores, colons or hyphens), not the label. Buildkite
reserves UUID-shaped keys. Register via the API; review or remove grants in
the crate's Settings page.

As an individual owner with a verified email, use a crate-scoped API token with
the `trusted-publishing` permission **outside CI**. Set `REGISTRY` to the enabled
registry's HTTPS origin and replace the example values:

```bash
printf 'Authorization: Bearer %s\n' "$OWNER_TOKEN" | curl -fsS -H @- \
  -A 'example-crate publisher setup' "$REGISTRY/api/v1/trusted_publishing/buildkite_configs" \
  --json '{"buildkite_config":{"crate":"example-crate",
    "organization_id":"0184990a-477b-4fa8-9968-496074483cee",
    "pipeline_id":"0184990a-4782-42b5-afc1-16715b10b8ff","step_key":"release"}}'
```

Use the same authentication to `GET` that endpoint with `?crate=example-crate`
or `DELETE` it with `/{id}` appended, using the returned `buildkite_config.id`.
Each crate can have five Buildkite entries. Each exchange covers **all** crates
matching the three values. Published versions expose the build and job UUIDs and
the reported commit, even for private pipelines.

## Publish from a native step

Run tests before releasing. Use a clean agent with Bash, curl, jq, stock Cargo and
a recent [Buildkite agent](https://buildkite.com/docs/agent/cli/reference/oidc).
Keep the script in a file to avoid interpolation during pipeline upload.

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

For another registry, change the endpoint, request its `TRUSTPUB_AUDIENCE`
(defaults to its domain), and use its Cargo registry name and corresponding
`CARGO_REGISTRIES_<NAME>_TOKEN` variable. Never give the job an owner token.
Request a fresh JWT on retry. The publish credential expires after 30 minutes
unless revoked earlier. Deleting a configuration does not revoke issued tokens.
