import { createClient } from '@crates-io/api-client';

import { loadApi } from '#lib/utils/api.ts';

export async function load({ fetch, parent }) {
  let { crate, ownersPromise } = await parent();

  let client = createClient({ fetch });
  let params = { query: { crate: crate.name } };
  let error = { message: 'Failed to load crate data' };
  let [owners, github, gitlab, buildkite] = await Promise.all([
    ownersPromise,
    loadApi(client.GET('/api/v1/trusted_publishing/github_configs', { params }), error),
    loadApi(client.GET('/api/v1/trusted_publishing/gitlab_configs', { params }), error),
    loadApi(client.GET('/api/v1/trusted_publishing/buildkite_configs', { params }), error),
  ]);

  return {
    owners,
    githubConfigs: github.github_configs,
    gitlabConfigs: gitlab.gitlab_configs,
    buildkiteConfigs: buildkite.buildkite_configs,
    enabled: {
      github: github.meta.provider_enabled,
      gitlab: gitlab.meta.provider_enabled,
      buildkite: buildkite.meta.provider_enabled,
    },
  };
}
