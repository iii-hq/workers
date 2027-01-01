import { EngineError, type FakeEngine } from './engine'
import type { Scene } from './scenes'
import { MINUTE, type Row, Transcript, type World } from './world'

/**
 * The model menu and the provider pages: every way to pay for a model, and
 * the functions those pages call (the router's configuration, the secrets
 * worker, the registry of workers).
 */

const CHAT = 'webhook-retries'

const PRICES: Record<string, [input: number, output: number]> = {
  'claude-opus-5-5': [5, 25],
  'claude-fable-5-2': [8, 40],
  'claude-sonnet-5-6': [3, 15],
  'claude-haiku-5-5': [1, 5],
  'gpt-5.5': [2, 12],
  'gpt-5.5-mini': [0.25, 2],
  'gemini-3.5-pro': [2, 12],
  'gemini-3.5-flash': [0.3, 2.5],
  'grok-5': [3, 15],
  'z-ai/glm-5': [0.6, 2.2],
  'moonshotai/kimi-k3': [0.6, 2.5],
  'deepseek/deepseek-v4': [0.27, 1.1],
}

const KEYS: Record<string, string> = {
  anthropic: 'ANTHROPIC_API_KEY',
  openai: 'OPENAI_API_KEY',
  google: 'GEMINI_API_KEY',
  xai: 'XAI_API_KEY',
  openrouter: 'OPENROUTER_API_KEY',
}

const efforts = ['low', 'medium', 'high'].map((effort) => ({
  effort,
  description: '',
}))

const model = (
  provider: string,
  id: string,
  name: string,
  extra: Row = {},
) => ({
  provider,
  id,
  display_name: name,
  context_window: 400_000,
  supports_thinking: true,
  supports_vision: true,
  supports_thinking_off: true,
  reasoning_efforts: efforts,
  ...extra,
})

const provider = (id: string, display_name: string, extra: Row = {}) => ({
  id,
  display_name,
  supports_model_listing: true,
  configured: true,
  available: true,
  ...extra,
})

/** Prices, keys by name, and one provider for each way to sign in. */
export function everyProvider(world: World): void {
  world.models = world.models.map((row) => {
    const price = PRICES[String(row.id)]
    return price
      ? { ...row, pricing: { input: price[0], output: price[1] } }
      : row
  })
  world.providers = [
    ...world.providers.map((row) => ({
      ...row,
      credential_env_var: KEYS[String(row.id)],
      credential_source: 'secret',
      credential_ref: `secret://${KEYS[String(row.id)]}`,
    })),
    provider('claude-code', 'Claude Code'),
    provider('openai-codex', 'Codex'),
    provider('github-copilot', 'GitHub Copilot'),
    provider('llamacpp', 'llama.cpp', {
      credential_env_var: 'LLAMACPP_API_KEY',
      credential_source: 'none',
    }),
    provider('deepseek', 'DeepSeek', {
      available: false,
      configured: false,
      credential_env_var: 'DEEPSEEK_API_KEY',
    }),
  ]
  world.models.push(
    model('claude-code', 'claude-opus-5-5', 'Opus 5.5', {
      context_window: 1_000_000,
    }),
    model('claude-code', 'claude-sonnet-5-6', 'Sonnet 5.6', {
      context_window: 1_000_000,
    }),
    model('openai-codex', 'gpt-5.5-codex', 'GPT-5.5 Codex'),
    model('llamacpp', 'qwen-4-coder', 'Qwen 4 Coder', {
      context_window: 64_000,
      reasoning_efforts: [],
      supports_thinking: false,
    }),
  )
}

const text = (description: string, extra: Row = {}) => ({
  type: 'string',
  description,
  ...extra,
})

const SLICE = {
  type: 'object',
  properties: {
    api_key: text('The key, or a reference to where it is kept.'),
    api_url: text('Where requests for this provider are sent.', {
      default: 'https://api.openai.com/v1',
    }),
    max_tokens: {
      type: 'integer',
      description: 'The most tokens one reply may contain.',
      minimum: 1,
      default: 32_000,
    },
    system_prompt: text('Sent before every conversation.', {
      default: 'You are a coding agent.',
    }),
  },
}

/** What the router gives a provider that declares no endpoint of its own. */
const LOCAL_SLICE = {
  type: 'object',
  properties: {
    api_key: text('The key, or a reference to where it is kept.'),
    api_url: { type: 'string' },
    max_tokens: {
      type: 'number',
      description: "Output tokens per request. Empty uses the model's maximum.",
    },
  },
}

const REGISTRY = [
  ['provider-groq', '2.1.0', 'Open models on Groq’s fast inference hardware.'],
  [
    'provider-mistral',
    '1.4.2',
    'Mistral and Codestral models with your Mistral API key, for code and long documents.',
  ],
  ['provider-bedrock', '1.0.9', 'Models in your own AWS account.'],
  ['provider-ollama', '1.2.0', 'Models that run on this computer with Ollama.'],
  ['provider-together', '0.9.1', 'Open models hosted by Together AI.'],
]

/** What `provider-bedrock` answers when it is added. */
const ADD_REFUSED =
  'compose::add failed: provider-bedrock needs an AWS region. Set AWS_REGION and try again.'

function providerPages(
  engine: FakeEngine,
  world: World,
  { registry = 'ok' }: { registry?: 'ok' | 'off' } = {},
): void {
  const ids = world.providers.map((row) => String(row.id))
  const secrets = new Map<string, Row>(
    Object.values(KEYS).map((name) => [
      name,
      {
        name,
        ref: `secret://${name}`,
        store: 'vault',
        hint: 'sk-…7Qx2',
        consumers: ['llm-router'],
        created_at: '2026-12-02T10:00:00Z',
        updated_at: '2026-12-02T10:00:00Z',
      },
    ]),
  )
  const schema = {
    type: 'object',
    properties: {
      providers: {
        type: 'object',
        properties: Object.fromEntries(
          ids.map((id) => [
            id,
            KEYS[id] || id === 'deepseek'
              ? SLICE
              : id === 'llamacpp'
                ? LOCAL_SLICE
                : {
                    type: 'object',
                    properties: { max_tokens: SLICE.properties.max_tokens },
                  },
          ]),
        ),
      },
    },
  }
  const router = {
    id: 'llm-router',
    name: 'LLM router',
    description: 'Providers and models',
    schema,
  }
  const values: Record<string, Row> = {
    'llm-router': {
      providers: Object.fromEntries(
        ids
          .filter((id) => KEYS[id])
          .map((id) => [id, { api_key: `secret://${KEYS[id]}` }]),
      ),
    },
    'iii-directory': { registry_search: registry === 'ok' },
  }
  const after = <T>(ms: number, value: () => T) =>
    new Promise<T>((done, fail) => {
      setTimeout(() => {
        try {
          done(value())
        } catch (error) {
          fail(error)
        }
      }, ms)
    })
  const keep = ({ name, store = 'vault', consumers = [] }: Row) => {
    const meta = {
      name,
      ref: `${store === 'env' ? 'env' : 'secret'}://${name}`,
      store,
      hint: 'sk-…n3Wk',
      consumers,
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
    }
    secrets.set(String(name), meta)
    return meta
  }
  let polls = 0
  engine.register({
    'directory::configuration-id': () => ({ id: 'iii-directory' }),
    'configuration::list': () => ({
      configurations: [
        router,
        {
          id: 'iii-directory',
          name: 'Directory',
          description: '',
          schema: null,
          metadata: { ui_form: 'directory' },
        },
      ],
    }),
    'configuration::schema': ({ id }) =>
      id === 'llm-router'
        ? router
        : { id, name: id, description: '', schema: null },
    'configuration::get': ({ id }) => ({ id, value: values[id] ?? {} }),
    'configuration::set': ({ id, value }) =>
      after(500, () => {
        const old_value = values[id] ?? null
        values[id] = value
        return { new_value: value, old_value }
      }),
    'secrets::status': () => ({
      vault_path: '/Users/acme/.iii/secrets.db',
      key_source: 'file',
      count: secrets.size,
      version: 1,
      env_file: '/Users/acme/iii/.env',
      env_count: 0,
    }),
    'secrets::get': ({ name }) => secrets.get(name) ?? null,
    'secrets::detect': ({ names }) => ({
      results: (names as string[]).map((name) => ({
        name,
        stored: secrets.has(name),
        sources: [],
      })),
    }),
    'secrets::set': (input) => after(700, () => keep(input)),
    'secrets::import': (input) => after(700, () => keep(input)),
    'secrets::access': (input) => after(300, () => keep(input)),
    'compose::add': ({ workers: [name] }) =>
      after(2_500, () => {
        if (name === 'provider-bedrock') {
          throw new EngineError('compose/failed', ADD_REFUSED)
        }
        world.workers.push(name)
        return { added: [name] }
      }),
    'ade::onboarding::scan': () => ({
      tools: [
        {
          id: 'claude-code',
          name: 'Claude Code',
          installed: true,
          signed_in: true,
          binary_path: '/Users/acme/.local/bin/claude',
          credentials_path: '~/.claude/.credentials.json',
          provider_worker: 'provider-claude-code',
        },
        {
          id: 'codex',
          name: 'Codex',
          installed: true,
          signed_in: false,
          provider_worker: 'provider-openai-codex',
        },
      ],
    }),
    'provider::github-copilot::login::start': () =>
      after(600, () => ({
        user_code: 'WDJB-MJHT',
        verification_uri: 'https://github.com/login/device',
        device_code: 'device',
        expires_in: 900,
        interval: 5,
      })),
    'provider::github-copilot::login::poll': () => {
      polls += 1
      return { status: polls > 3 ? 'ok' : 'pending' }
    },
    'router::models::list': ({ provider: of }: Row = {}) => ({
      models: world.models.filter((row) => !of || row.provider === of),
    }),
    ...Object.fromEntries(
      ids.map((id) => [
        `provider::${id}::refresh_models`,
        () =>
          after(900, () => ({
            count: world.models.filter((row) => row.provider === id).length,
          })),
      ]),
    ),
  })
}

/** The registry is another website: this page answers for it. */
function fakeRegistry(state: 'ok' | 'down' | 'slow'): void {
  const real = window.fetch.bind(window)
  window.fetch = (input, init) => {
    const url = String(input instanceof Request ? input.url : input)
    if (!url.startsWith('https://api.workers.iii.dev')) return real(input, init)
    if (state === 'slow') return new Promise(() => undefined)
    if (state === 'down')
      return Promise.reject(new TypeError('Failed to fetch'))
    return Promise.resolve(
      Response.json({
        workers: REGISTRY.map(([name, version, description]) => ({
          name,
          version,
          description,
          tags: ['provider'],
        })),
        pagination: { has_more: false },
      }),
    )
  }
}

type Options = { registry?: 'ok' | 'down' | 'slow' | 'off' }

function scene(
  about: string,
  patch: (world: World) => void = () => undefined,
  { registry = 'ok', ...options }: Options = {},
): Scene {
  let world: World | undefined
  return {
    about,
    open: 'new',
    patch(next) {
      world = next
      everyProvider(next)
      patch(next)
      fakeRegistry(registry === 'off' ? 'ok' : registry)
    },
    after(engine) {
      if (world)
        providerPages(engine, world, {
          ...options,
          registry: registry === 'off' ? 'off' : 'ok',
        })
    },
  }
}

const change = (world: World, id: string, set: Row) => {
  world.providers = world.providers.map((row) =>
    row.id === id ? { ...row, ...set } : row,
  )
}

const without = (world: World, id: string) => {
  world.models = world.models.filter((row) => row.provider !== id)
}

/** An agent that asked the router for its models. */
function patchCatalogue(world: World) {
  const t = new Transcript('mc', world.now - 4 * MINUTE)
  const row = (id: string, display_name: string, extra: Row) => ({
    id,
    provider: 'anthropic',
    display_name,
    supports_thinking: true,
    supports_tools: true,
    supports_vision: true,
    supports_cache: true,
    ...extra,
  })
  t.user('Which Anthropic models can I use here?')
  t.calls([
    {
      fn: 'router::models::list',
      input: { provider: 'anthropic' },
      details: {
        models: [
          row('claude-fable-5-2', 'Fable 5.2', {
            context_window: 1_000_000,
            max_output_tokens: 128_000,
            supports_xhigh: true,
            pricing: { input: 8, output: 40, cache_read: 0.2, cache_write: 10 },
          }),
          row('claude-haiku-5-5', 'Haiku 5.5', {
            context_window: 1_000_000,
            max_output_tokens: 64_000,
            pricing: { input: 1, output: 5 },
          }),
        ],
      },
      tookMs: 40,
    },
  ])
  t.agent('Two: Fable 5.2 and Haiku 5.5.')
  const found = world.sessions.get(CHAT)
  if (found) found.entries = t.entries
}

/** A conversation longer than the next model holds: pick one in the menu. */
function switchScene(answer: 'ok' | 'busy'): Scene {
  const base = scene(
    answer === 'ok'
      ? 'Switching to a smaller model compacts first'
      : 'The compaction a switch needs is refused',
  )
  return {
    ...base,
    open: CHAT,
    after(engine) {
      base.after?.(engine)
      engine.register({
        'context::assemble': () => ({
          token_count: 190_000,
          usable: 48_000,
          model_resolved: true,
        }),
        'harness::compact': () =>
          new Promise((done) => {
            setTimeout(
              () =>
                done(
                  answer === 'ok'
                    ? {
                        status: 'ok',
                        message: 'Compacted',
                        tokens_before: 190_000,
                        summary: 'The conversation so far, in a few lines.',
                        entry_ids: ['e_compact_switch'],
                      }
                    : { status: 'busy' },
                ),
              4000,
            )
          }),
      })
    },
  }
}

export const MODEL_SCENES: Record<string, Scene> = {
  models: scene('The model menu with every way to pay, and the library'),
  'models-pinned': scene('The same, with favorites chosen', () => {
    localStorage.setItem(
      'iii-chat-pinned-models',
      JSON.stringify([
        { id: 'anthropic::claude-opus-5-5', effort: 'high' },
        { id: 'claude-code::claude-sonnet-5-6', effort: 'medium' },
        { id: 'openai::gpt-5.5', effort: 'high' },
      ]),
    )
  }),
  'models-refused': scene('OpenAI refuses its key', (world) => {
    without(world, 'openai')
    change(world, 'openai', {
      configured: false,
      credential_error: 'Incorrect API key provided. (HTTP 401)',
    })
  }),
  'models-nokey': scene('OpenAI has no key yet', (world) => {
    without(world, 'openai')
    change(world, 'openai', { configured: false, credential_source: 'none' })
  }),
  'models-local-down': scene('No llama.cpp server answers', (world) => {
    without(world, 'llamacpp')
  }),
  'models-xai': scene('xAI has no credits', (world) => {
    change(world, 'xai', {
      discovery: {
        outcome: 'billing',
        http_status: 403,
        stale: true,
        checked_at_ms: world.now,
      },
    })
  }),
  'models-catalogue': {
    about: 'A call that listed the models',
    open: CHAT,
    patch: patchCatalogue,
  },
  'models-switch': switchScene('ok'),
  'models-switch-fails': switchScene('busy'),
  'models-registry-down': scene('The registry does not answer', undefined, {
    registry: 'down',
  }),
  'models-registry-slow': scene('The registry is slow', undefined, {
    registry: 'slow',
  }),
  'models-registry-off': scene('Registry search is off', undefined, {
    registry: 'off',
  }),
}
