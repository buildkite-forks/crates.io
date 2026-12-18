import { http } from '../utils/openapi-http.js';
import gitHubConfigs from './trustpub/github-configs.js';
import gitLabConfigs from './trustpub/gitlab-configs.js';

export default [
  ...gitHubConfigs,
  ...gitLabConfigs,
  http.get('/api/v1/trusted_publishing/buildkite_configs', ({ response }) =>
    response(200).json({ buildkite_configs: [], meta: { total: 0, next_page: null, provider_enabled: false } }),
  ),
];
