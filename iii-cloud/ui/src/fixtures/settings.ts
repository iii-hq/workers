// Secrets and variables boards (Env4): manage-settings. dev reads six names; STRIPE_SECRET_KEY changed 2 minutes
// after the serving deployment started, so the restart notice shows.

import type { Status, Values } from '../types'
import { apiPath, type Board, base, check, DEPLOY_BASE, ENV, project, T } from './base'
import { valueItem } from './values'

/** The board's `dev`: an environment on its own branch, beside production. */
export const DEV = { id: '2f6e1d0c-8b7a-4c5d-9e3f-1a2b3c4d5e6f', name: 'dev', production: false, branch: 'dev' }

const ready = check(true, false)

export const settingsStatus: Status = {
  ...base,
  project: {
    ...project(true),
    default_branch: 'main',
    environment: { ...DEV, manifest: 'api/worker-compose-prod.yaml', url: 'https://registry-2-dev.iii.cloud' },
    environments: [ENV, DEV],
    workspace: { mode: 'worktree', path: '~/workspaces/registry-iii-cloud', branch: 'iii-cloud/ready-dev' },
  },
  check: { ...ready, environment_id: DEV.id },
  // What dev serves: started 30 minutes ago, before STRIPE_SECRET_KEY changed.
  deploys: [
    {
      ...DEPLOY_BASE,
      id: 'dep-dev-9c04e7f',
      number: 18,
      environment_id: DEV.id,
      commit: { sha: '9c04e7f1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7', message: 'Rank search by stars' },
      status: 'ready',
      outcome: 'ready',
      pr: null,
      created_at: T(30),
      finished_at: T(25),
    },
  ],
}

const variable = (
  name: string,
  type: 'secret' | 'variable',
  status: 'set' | 'empty_default',
  applies: string | null,
  min: number | null,
  more: { value?: string; required_by?: string[] } = {},
) => ({
  name,
  type,
  value: more.value ?? null,
  status,
  required_by: more.required_by ?? [],
  applies,
  updated_at: min === null ? null : T(min),
})

/** `GET …/variables`: what iii cloud has for dev, and when each one reaches the machines. */
export const devVariables = {
  variables: [
    variable('STRIPE_SECRET_KEY', 'secret', 'set', 'after_restart:app,jobs', 2, { required_by: ['billing'] }),
    variable('GITHUB_CLIENT_SECRET', 'secret', 'set', 'live', 60 * 13),
    variable('GITHUB_CLIENT_ID', 'variable', 'set', 'live', 60 * 13, { value: 'Iv1.8a61f9b3a7aba766' }),
    variable('SEARCH_WEIGHT_STARS', 'variable', 'set', null, 28, { value: '0.35' }),
    variable('ASSET_BUCKET_KEY', 'secret', 'empty_default', null, null),
    // Set in iii cloud's console; no compose file reads it.
    variable('LEGACY_FLAG', 'variable', 'set', 'live', 60 * 24, { value: 'on' }),
  ],
}

const item = (name: string, over: Parameters<typeof valueItem>[1]) =>
  valueItem(name, { containers: ['search'], ...over })

/** `iii-cloud::values`: the six names api/worker-compose-prod.yaml reads in dev. */
export const devSecretValues: Values = {
  environment_id: DEV.id,
  environment: DEV.name,
  manifest: 'api/worker-compose-prod.yaml',
  read_from: 'workspace',
  cloud: 'read',
  save: 'ok',
  items: [
    item('STRIPE_SECRET_KEY', { need: 'required', default: null, in_cloud: 'set', containers: ['billing'] }),
    item('GITHUB_CLIENT_SECRET', { need: 'required', default: null, in_cloud: 'set' }),
    item('GITHUB_CLIENT_ID', { type: 'variable', in_cloud: 'set', value: 'Iv1.8a61f9b3a7aba766' }),
    item('SEARCH_WEIGHT_STARS', { type: 'variable', in_cloud: 'set', value: '0.35' }),
    item('DATABASE_PRIMARY_URL', { need: 'required', default: null, database: true, containers: ['api'] }),
    item('ASSET_BUCKET_KEY', {}),
  ],
}

/* ── Ov20–Ov24: registry · dev's place, in the states the boards draw ───────────────────────────── */

const OPTIONAL = [
  'ANTHROPIC_API_KEY',
  'OPENAI_API_KEY',
  'GOOGLE_SERVICE_ACCOUNT_JSON',
  'POSTHOG_API_KEY',
  'POSTHOG_HOST',
  'RESEND_API_KEY',
  'SLACK_BOT_TOKEN',
  'SLACK_CHANNEL_ID',
  'TYPESENSE_API_KEY',
  'REGISTRY_PUBLISH_TOKEN',
  'GHCR_TOKEN',
]
const registry = (name: string, over: Parameters<typeof valueItem>[1]) =>
  valueItem(name, { containers: ['registry'], ...over })
const SET_NAMES = ['GH_APP_PRIVATE_KEY', 'GITHUB_CLIENT_SECRET', 'GITHUB_CLIENT_ID', 'SEARCH_WEIGHT_STARS']
const setItem = (name: string) =>
  registry(name, {
    need: 'required',
    default: null,
    in_cloud: 'set',
    type: name.includes('_ID') || name.includes('STARS') ? 'variable' : 'secret',
    value: name === 'GITHUB_CLIENT_ID' ? 'Iv1.8a61f9b3a7aba766' : name === 'SEARCH_WEIGHT_STARS' ? '0.35' : null,
  })
/** The two names that need a value, the four set ones, the eleven optional ones and the database. */
const registryItems = (needsSet = false) => [
  registry('SESSION_SECRET', {
    need: 'required',
    default: null,
    in_cloud: needsSet ? 'set' : 'unset',
  }),
  registry('APP_BASE_URL', {
    need: 'required',
    default: null,
    type: 'variable',
    in_cloud: needsSet ? 'set' : 'unset',
    value: needsSet ? 'https://registry-dev.iii.cloud' : null,
    suggestions: [{ source: 'env_url', url: 'https://registry-dev.iii.cloud', preselect: true }],
  }),
  ...SET_NAMES.map(setItem),
  ...OPTIONAL.map((name) =>
    registry(name, {
      suggestions:
        name === 'POSTHOG_API_KEY'
          ? [{ source: 'env_file', file: '.env.production', preselect: true, local: false }]
          : [],
    }),
  ),
  registry('DATABASE_PRIMARY_URL', { need: 'required', default: null, database: true }),
]
const registryValues = (needsSet = false): Values => ({
  environment_id: DEV.id,
  environment: DEV.name,
  manifest: 'worker-compose.yaml',
  read_from: 'workspace',
  cloud: 'read',
  save: 'ok',
  items: registryItems(needsSet),
})
const BUILTINS = [
  'IIICLOUD_URL',
  'IIICLOUD_ENVIRONMENT',
  'IIICLOUD_PROJECT',
  'IIICLOUD_TEAM',
  'IIICLOUD_COMMIT',
  'IIICLOUD_DEPLOY',
]
const registryVariables = (changedMin = 60 * 13) => ({
  variables: [
    variable('GH_APP_PRIVATE_KEY', 'secret', 'set', 'after_restart:app', changedMin),
    variable('GITHUB_CLIENT_SECRET', 'secret', 'set', 'live', 60 * 24 * 2),
    variable('GITHUB_CLIENT_ID', 'variable', 'set', 'live', 60 * 24 * 2, { value: 'Iv1.8a61f9b3a7aba766' }),
    variable('SEARCH_WEIGHT_STARS', 'variable', 'set', null, 60 * 24 * 2, { value: '0.35' }),
    ...BUILTINS.map((n) => ({ ...variable(n, 'variable', 'set', null, null), type: 'builtin' })),
  ],
})
const REQUIRED_BY = { required_by: ['registry'] }
const withRequired = (vars: ReturnType<typeof registryVariables>) => ({
  variables: vars.variables.map((v) => (v.name === 'GH_APP_PRIVATE_KEY' ? { ...v, ...REQUIRED_BY } : v)),
})
const registryBoard = (over: Partial<Board> = {}): Board => ({
  status: settingsStatus,
  context: { at: 'secrets', env: DEV.id },
  values: registryValues(),
  cloud: {
    [apiPath('/variables', DEV.id)]: withRequired(registryVariables()),
    [apiPath('/config/versions', DEV.id)]: {
      versions: [
        {
          number: 7,
          status: 'good',
          deployment_id: null,
          applied_by: 'u1',
          applied_at: T(60 * 5),
          restarts: ['app'],
        },
      ],
    },
  },
  ...over,
})

const manageSettings: Board = {
  status: settingsStatus,
  context: { at: 'secrets', env: DEV.id },
  values: devSecretValues,
  // registry's dev has no configuration version yet.
  cloud: { [apiPath('/variables', DEV.id)]: devVariables, [apiPath('/config/versions', DEV.id)]: { versions: [] } },
}

// Literal keys, like the other area modules: `board('manage-settings')` type-checks.
export const boards = {
  'manage-settings': manageSettings,
  // Ov20: two names need a value, four are set, eleven are optional.
  'secrets-place': registryBoard(),
  'secrets-place-phone': { ...registryBoard(), width: 390 },
  // Ov21: nothing declared; everything needed set; iii cloud didn't answer; a value changed after the deploy; loading.
  'secrets-empty': registryBoard({
    values: { ...registryValues(), items: [] },
    cloud: {
      [apiPath('/variables', DEV.id)]: { variables: [] },
      [apiPath('/config/versions', DEV.id)]: { versions: [] },
    },
  }),
  'secrets-allset': registryBoard({ values: registryValues(true) }),
  'secrets-unanswered': registryBoard({ cloud: {} }),
  'secrets-changed': registryBoard({
    cloud: { ...registryBoard().cloud, [apiPath('/variables', DEV.id)]: withRequired(registryVariables(2)) },
  }),
  'secrets-loading': registryBoard(),
}
