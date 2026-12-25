/** What the code of each project reads, and what each environment has of it (`iii-cloud::values`). Of a secret only whether it is set. */
import type { Json } from './world'

/** `*`: a secret that is set; null: nothing is set. */
type Had = Record<string, string | null>
const ENVS: Record<string, [name: string, had: Had]> = {
  'shop-prod': [
    'production',
    {
      GIFT_CARD_SIGNING_KEY: null,
      HTTP_TIMEOUT_MS: '5000',
      WAREHOUSE_URL: 'https://wh2.acme.example',
      LOG_LEVEL: null,
      WAREHOUSE_KEY: '*',
      SENDER: 'shop',
    },
  ],
  'shop-stg': [
    'staging',
    {
      GIFT_CARD_SIGNING_KEY: '*',
      HTTP_TIMEOUT_MS: '10000',
      WAREHOUSE_URL: 'https://wh-test.acme.example',
      LOG_LEVEL: 'debug',
      WAREHOUSE_KEY: '*',
      SENDER: 'shop',
    },
  ],
  'shop-dev': [
    'dev',
    {
      GIFT_CARD_SIGNING_KEY: '*',
      HTTP_TIMEOUT_MS: '10000',
      WAREHOUSE_URL: 'https://wh-test.acme.example',
      LOG_LEVEL: 'debug',
      WAREHOUSE_KEY: '*',
      SENDER: 'shop',
    },
  ],
  'cour-prod': ['production', { PUSH_KEY: '*', MAP_KEY: '*' }],
  'cour-stg': ['staging', { PUSH_KEY: null, MAP_KEY: '*' }],
  'supp-prod': ['production', { CHAT_WEBHOOK_SECRET: null, LOG_LEVEL: null, REPLY_FROM: 'support@acme.example' }],
  'supp-stg': ['staging', { CHAT_WEBHOOK_SECRET: '*', LOG_LEVEL: 'debug', REPLY_FROM: 'test@acme.example' }],
  'docs-prod': ['production', {}],
}
const DEFAULTS: Record<string, string> = { LOG_LEVEL: 'info' }

export const item = (name: string, value: string | null, more: Json = {}): Json => ({
  name,
  need: DEFAULTS[name] ? 'has_default' : 'required',
  default: DEFAULTS[name] ?? null,
  type: value !== null && value !== '*' ? 'variable' : 'secret',
  database: false,
  containers: ['api'],
  line: 12,
  in_cloud: value === null ? 'unset' : 'set',
  value: value === '*' ? null : value,
  updated_at: null,
  asked: null,
  suggestions: [],
  invalid_name: null,
  here: 'not_needed',
  here_file: null,
  skipped: false,
  filled_by_agent: null,
  ...more,
})

export const valuesOf = (env: string, items?: Json[]): Json => {
  const [name, had] = ENVS[env] ?? ['production', {}]
  return {
    environment_id: env,
    environment: name,
    manifest: 'worker-compose.yaml',
    read_from: 'checkout',
    cloud: 'read',
    save: 'ok',
    items: items ?? Object.entries(had).map(([n, value]) => item(n, value)),
  }
}
