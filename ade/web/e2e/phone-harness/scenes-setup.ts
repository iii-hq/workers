import {
  onboardingWizardAvailable,
  requestOnboardingWizard,
  type WizardStepId,
} from '@/lib/onboarding/open'
import { EngineError, type FakeEngine, type Handler } from './engine'
import type { Scene } from './scenes'
import type { World } from './world'

/** Setup ("Set up the harness"), one scene per step. */

const tool = (id: string, name: string, signedIn: boolean) => ({
  id,
  name,
  installed: true,
  signed_in: signedIn,
  provider_worker: `provider-${id}`,
})

function keyless(world: World) {
  world.sessions.clear()
  world.turns.clear()
  world.models = []
  world.providers = world.providers.map((row) => ({
    ...row,
    configured: false,
    credential_source: 'none',
    credential_env_var: `${String(row.id).toUpperCase()}_API_KEY`,
  }))
  world.workers = world.workers.filter((name) => !name.startsWith('provider-'))
}

function step(
  about: string,
  at: WizardStepId,
  {
    patch = keyless,
    tools = [],
    functions = {},
  }: {
    patch?: (world: World) => void
    tools?: unknown[]
    functions?: Record<string, Handler>
  } = {},
): Scene {
  return {
    about,
    open: 'new',
    patch,
    after(engine: FakeEngine) {
      engine.register({
        'ade::onboarding::scan': () => ({ tools }),
        'secrets::detect': () => ({ keys: [] }),
        ...functions,
      })
      const ask = setInterval(() => {
        if (!onboardingWizardAvailable()) return
        clearInterval(ask)
        requestOnboardingWizard(at)
      }, 100)
    },
  }
}

const never = () => new Promise(() => undefined)

export const SETUP_SCENES: Record<string, Scene> = {
  'setup-welcome': step('Setup, its first step', 'welcome'),
  'setup-found': step('Two agents on this machine are signed in', 'models', {
    patch: () => undefined,
    tools: [
      tool('claude-code', 'Claude Code', true),
      tool('openai-codex', 'Codex', true),
    ],
  }),
  'setup-ready': step('Everything found is connected already', 'models', {
    patch: () => undefined,
  }),
  'setup-connecting': step('The agents that were found connect', 'models', {
    tools: [
      tool('claude-code', 'Claude Code', true),
      tool('openai-codex', 'Codex', true),
    ],
    functions: {
      'compose::add': never,
      'compose::list': () => ({ services: [] }),
    },
  }),
  'setup-models': step('Nothing is signed in: every provider', 'models'),
  'setup-browser': step('The machine has no Chromium', 'browser', {
    patch(world) {
      keyless(world)
      world.workers.push('browser')
    },
    functions: {
      'browser::chromium::status': () => ({ found: false, engine: 'chromium' }),
      'browser::doctor': () => ({ ok: false }),
    },
  }),
  'setup-judge': step('Decision models', 'judge'),
  'setup-explore': step('Where to start', 'explore', {
    patch: () => undefined,
  }),
}

/** Folders and worktrees, for the pickers and the browser behind them. */
const HOME = '/Users/acme'
const TREE: Record<string, string[]> = {
  [HOME]: ['Desktop', 'Documents', 'Downloads', 'Projects'],
  [`${HOME}/Projects`]: [
    'acme-api',
    'acme-web',
    'design-tokens',
    'infra',
    'notes',
    'playground',
    'status-page',
    'vault',
  ],
  [`${HOME}/Projects/acme-api`]: ['docs', 'migrations', 'src', 'tests'],
}
const tree = (
  n: number,
  branch: string,
  lifecycle: string,
  status: object | null,
  session = '',
) => ({
  worktree_id: `wt_0000000${n}`,
  repo_path: `${HOME}/Projects/${n > 3 ? 'acme-web' : 'acme-api'}`,
  path: `${HOME}/.iii/worktrees/wt_0000000${n}`,
  branch,
  lifecycle,
  session_id: session || null,
  status: status && {
    clean: true,
    ahead: 0,
    behind: 0,
    staged: 0,
    unstaged: 0,
    untracked: 0,
    conflicted: 0,
    unpushed: 0,
    in_rebase: false,
    ...status,
  },
})

export const PLACE_SCENES: Record<string, Scene> = {
  places: {
    about:
      'A new chat with folders, a folder that cannot be read, and worktrees',
    open: 'new',
    after(engine) {
      engine.register({
        'shell::workspace::roots': () => ({ roots: [HOME] }),
        'shell::workspace::list': ({ path }) => {
          const at = String(path)
            .replace(/^~/, HOME)
            .replace(/(.)\/$/, '$1')
          if (at.endsWith('/vault'))
            throw new EngineError('C215', `${at}: permission denied`)
          return {
            path: at,
            entries: (TREE[at] ?? []).map((name) => ({
              name,
              path: `${at}/${name}`,
              kind: 'dir',
            })),
          }
        },
        'harness::filesystem::info': () => ({ default_root: HOME, home: HOME }),
        'worktree::list': () => ({
          worktrees: [
            tree(
              1,
              'feat/retry-policy',
              'claimed',
              { clean: false, ahead: 2 },
              'webhook-retries',
            ),
            tree(2, 'fix/slow-tests', 'active', { ahead: 1 }),
            tree(3, 'chore/upgrade-deps', 'land-blocked', { conflicted: 2 }),
            tree(
              4,
              'feat/status-page-with-a-rather-long-branch-name',
              'orphaned',
              null,
            ),
          ],
        }),
      })
    },
  },
}
