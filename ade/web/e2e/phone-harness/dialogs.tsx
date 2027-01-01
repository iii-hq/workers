/*
 * The harnesses, accounts, agents and conversation details in the states the
 * app reaches only through a sign-in or a worker's answer, each on a page of
 * its own over a fake engine: nothing here signs a real account in or out.
 * `/e2e/phone-harness/dialogs.html?scene=acp-code&theme=dark`.
 */
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { type ReactNode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import {
  AccountColorDialog,
  AddAccountDialog,
  RemoveAccountDialog,
  RenameAccountDialog,
} from '@/components/chat/AccountDialogs'
import { AcpSignInDialog } from '@/components/chat/AcpSignInDialog'
import { AgentProfilePicker } from '@/components/chat/AgentProfilePicker'
import { AutocompactDialog } from '@/components/chat/AutocompactDialog'
import { ClaudeAccountsDialog } from '@/components/chat/ClaudeAccountsDialog'
import { ClaudeSignInDialog } from '@/components/chat/ClaudeSignInDialog'
import { ConversationDetailsDialog } from '@/components/chat/ConversationDetailsDialog'
import { HarnessPicker } from '@/components/chat/HarnessPicker'
import { PlaceSheet } from '@/components/chat/PlaceSheet'
import type { SystemPromptState } from '@/components/chat/system-prompt-selection'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { seedChatSettingsForTests } from '@/hooks/use-chat-settings'
import {
  type ClaudeAccount,
  seedClaudeAccountsForTests,
} from '@/lib/backend/claude-accounts'
import type { AgentEntry } from '@/lib/backend/directory-prompts'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { type HarnessEntry, parseHarnessCatalog } from '@/lib/harnesses'
import { __setIiiClientDepsForTests } from '@/lib/iii-client'
import {
  splitsFixture,
  usageFixture,
} from '@/stories/fixtures/claude-accounts-fixtures'
import { EngineError, FakeEngine, type Handler } from './engine'
import '@/index.css'

const NOW = Date.now()
const MINUTE = 60_000
const never = () => new Promise(() => {})
const scene = new URLSearchParams(location.search).get('scene') ?? 'index'

/* ── the engine ─────────────────────────────────────────────────────── */

const acp = (state: string, rest: Record<string, unknown> = {}) => ({
  id: 's1',
  agent: 'codex',
  state,
  version: 2,
  methods: [
    {
      id: 'device',
      name: 'Device code',
      description: 'Sign in on any device with a short code',
    },
    {
      id: 'browser',
      name: 'Browser',
      description: 'Opens a page on the computer that runs iii',
    },
    { id: 'key', name: 'API key', description: 'Paste a key you already have' },
  ],
  other_ways: true,
  ...rest,
})
const code = {
  url: 'https://example.com/device',
  message: 'Sign in and enter this code:',
  code: 'ABCD-EFGH',
}
const SCREEN =
  '\x1b[1mWelcome to OpenCode\x1b[0m\r\n\r\n? Select login method\r\n\x1b[36m❯ Claude account with subscription\x1b[0m\r\n  Anthropic Console account\r\n  3rd-party platform\r\n\r\nOpen this page to sign in:\r\nhttps://example.com/oauth/authorize?code=true&client_id=9d1c250a\r\n\r\nPaste code here if prompted > '
const terminal = {
  cols: 48,
  rows: 20,
  owner: 'w1',
  secret: {
    output: btoa(String.fromCharCode(...new TextEncoder().encode(SCREEN))),
    output_start: 0,
  },
}
const ACP: Record<string, unknown> = {
  'acp-choose': acp('choose'),
  'acp-code': acp('waiting', { secret: code }),
  'acp-checking': acp('checking'),
  'acp-done': acp('done'),
  'acp-cancelled': acp('cancelled'),
  'acp-failed': acp('failed', {
    secret: { message: 'Codex closed the sign-in: the code expired.' },
  }),
  'acp-terminal': acp('terminal', terminal),
}

const engine = new FakeEngine()
const functions: Record<string, Handler> = {
  'acp-client::sign_in::start': () =>
    scene === 'acp-starting' ? never() : ACP[scene],
  'acp-client::sign_in::status': ({ output_offset }) =>
    output_offset === 0 ? ACP[scene] : never(),
  'acp-client::sign_in::input': () => ({}),
  'acp-client::sign_in::cancel': () => acp('cancelled', { version: 9 }),
  'acp-client::sign_in::choose': () =>
    acp('waiting', { version: 3, secret: code }),
  'tmux::accounts::login_start': () => {
    if (scene === 'claude-starting') return never()
    if (scene === 'claude-failed')
      throw new EngineError(
        'invocation_failed',
        'handler error: {"code":"start_failed","message":"The worker could not reach claude.ai."}',
      )
    return {
      login_id: 'l1',
      account: 'personal',
      url: 'https://claude.ai/oauth/authorize?code=true',
      expires_at_ms: Date.now() + 10 * MINUTE - 19_000,
    }
  },
  'tmux::accounts::login_code': () => {
    if (scene === 'claude-checking') return never()
    if (scene === 'claude-rejected')
      throw new EngineError(
        'invocation_failed',
        'handler error: {"code":"rejected","message":"rejected"}',
      )
    return {
      account: { id: 'personal', name: 'Personal', email: 'me@home.dev' },
    }
  },
  'tmux::accounts::login_cancel': () => ({}),
  'tmux::accounts::remove': () => never(),
  'harness::autocompact::models': () => ({
    models: [
      {
        provider: 'anthropic',
        model: 'claude-opus-5-5',
        name: 'Opus 5.5',
        context_window: 1_000_000,
        usable: 916_000,
        last_used_ms: NOW - MINUTE,
      },
      {
        provider: 'claude-code',
        model: 'claude-haiku-5-5',
        name: 'Haiku 5.5 (Claude Code)',
        context_window: 200_000,
        usable: 116_000,
        last_used_ms: NOW - 2 * MINUTE,
      },
    ],
  }),
  'harness::autocompact::log': () => ({
    entries: [
      {
        session_id: 's-webhooks',
        title: 'Webhook retries',
        at_ms: NOW - 5 * MINUTE,
        trigger: 'auto',
        threshold_tokens: 160_000,
        context_before: 161_000,
        context_after: 31_000,
        rule: {
          scope: 'project',
          project_id: 'prj_web',
          project_name: 'acme-web',
        },
      },
      {
        session_id: 's-ledger',
        title: 'Ledger reconciliation',
        at_ms: NOW - 120 * MINUTE,
        trigger: 'auto',
        threshold_tokens: 400_000,
        context_before: 401_000,
        context_after: 40_000,
        rule: { scope: 'global' },
      },
    ],
  }),
}
engine.register(functions)
__setIiiClientDepsForTests({
  resolveWsUrl: () => 'ws://phone-harness.invalid',
  resolveNamespace: async () => undefined,
  savedEngine: () => undefined,
  registerWorker: () => engine.sdk(),
})

/* ── the stores ─────────────────────────────────────────────────────── */

const PROJECTS: ChatProject[] = [
  {
    id: 'prj_web',
    name: 'acme-web',
    color: 'blue',
    folders: ['/home/me/acme/web'],
    autocompact: { mode: 'tokens', tokens: 160_000 },
    created_at_ms: 1,
    updated_at_ms: 1,
  },
  {
    id: 'prj_billing',
    name: 'billing-api',
    color: 'green',
    folders: ['/home/me/acme/billing', '/home/me/acme/ledger'],
    account: { mode: 'pinned', account_id: 'personal' },
    created_at_ms: 1,
    updated_at_ms: 1,
  },
]
setChatCapabilitiesForTests({
  harnessRetry: true,
  tmuxAccounts: true,
  tmuxCredential: true,
  projects: true,
  autocompact: true,
  chatSettings: true,
})
const usage = usageFixture(NOW)
seedClaudeAccountsForTests({
  usage,
  splits: splitsFixture(NOW),
  gate: scene === 'accounts-gate' ? 'install' : 'full',
})
seedChatProjectsForTests(PROJECTS)
seedChatSettingsForTests({
  descriptions: { agent_writes: true },
  autocompact: { mode: 'tokens', tokens: 400_000 },
})

const account = (id: string) =>
  usage.claude?.accounts.find((a) => a.id === id) as ClaudeAccount

/* ── the scenes ─────────────────────────────────────────────────────── */

const noop = () => {}
const target = {
  id: 'personal',
  name: 'Personal',
  color: 'violet',
  email: null,
  isNew: true,
}
const codex = { agent: 'codex', name: 'Codex' }

const catalog = parseHarnessCatalog({
  default: 'iii',
  harnesses: [
    {
      id: 'iii',
      name: 'iii',
      description: 'Built in: any model, your functions and agents',
      state: 'ready',
    },
    {
      id: 'claude-code',
      name: 'Claude Code',
      mark: 'claude-code',
      description: 'Your Claude account',
      state: 'ready',
      capabilities: { switch_from: true, switch_to: true },
    },
    {
      id: 'codex',
      name: 'Codex',
      mark: 'codex',
      description: 'Codex ACP 0.14, over ACP',
      detail: "Sign in from this harness's settings",
      state: 'sign_in',
      capabilities: { switch_from: true, switch_to: true },
    },
    {
      id: 'opencode',
      name: 'OpenCode',
      mark: 'opencode',
      detail: 'Not on this engine',
      state: 'install',
    },
    {
      id: 'antigravity',
      name: 'Antigravity',
      detail: 'Turned off',
      state: 'soon',
    },
  ],
})

const agent = (
  id: string,
  name: string,
  description: string,
  rest: Partial<AgentEntry> = {},
): AgentEntry => ({
  id,
  name,
  description,
  logo: null,
  icon: null,
  model: null,
  skill_count: 0,
  modified_at: '2026-11-01T00:00:00Z',
  ...rest,
})
const AGENTS = [
  agent(
    'default',
    'Default',
    'Use for general questions and development tasks in your project.',
  ),
  agent(
    'deepwork',
    'Deepwork',
    'Use for big goals: plans tickets, runs agents in parallel, reviews the work.',
    { source: { kind: 'kit', kit: 'iii/deepwork' } },
  ),
  agent('reviewer', 'Reviewer', 'Reads a change and says what is wrong.', {
    icon: 'search',
  }),
  agent(
    'worker-builder',
    'Worker Builder',
    'Plans an iii worker with you before any code is written.',
    { icon: 'code', source: { kind: 'kit', kit: 'ade-kit' } },
  ),
  agent(
    'workflow',
    'Workflow',
    'Use for any goal: does a small one itself, runs a larger one as checked tickets.',
  ),
]

function Agents({ locked = false }: { locked?: boolean }) {
  const [prompt, setPrompt] = useState<SystemPromptState>({
    choice: 'default',
    strategy: 'enrich',
    namedBody: '',
    customText: '',
    addons: [],
  })
  const [profile, setProfile] = useState<
    Parameters<typeof AgentProfilePicker>[0]['agentProfile']
  >({ id: 'default', name: 'Default' } as never)
  return (
    <AgentProfilePicker
      systemPrompt={prompt}
      onSystemPromptChange={setPrompt}
      agentEntries={AGENTS}
      agentProfile={profile}
      onAgentProfileChange={setProfile}
      selectionLocked={locked}
      onPickInNewChat={locked ? noop : undefined}
      kitUpdates={[
        { kit: 'ade-kit', current: '1.4.0', available: '2.0.0', major: true },
        {
          kit: 'iii/deepwork',
          current: '1.2.0',
          available: '1.3.0',
          major: false,
        },
      ]}
    />
  )
}

function Harnesses({
  value: first,
  started,
}: {
  value: string
  started?: boolean
}) {
  const [value, setValue] = useState(first)
  return (
    <HarnessPicker
      catalog={catalog}
      value={value}
      locked={false}
      onChange={setValue}
      switchBlock={
        started
          ? (entry: HarnessEntry) =>
              entry.capabilities.switch_to
                ? null
                : `${entry.name} can’t take over a chat yet`
          : undefined
      }
    />
  )
}

/** A dialog over a page, which can be opened again. */
function Opens({
  children,
}: {
  children: (open: boolean, set: (open: boolean) => void) => ReactNode
}) {
  const [open, setOpen] = useState(true)
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Open
      </button>
      {children(open, setOpen)}
    </>
  )
}

function Details(props: {
  section?: 'account' | 'autocompact'
  sideChat?: boolean
  fail?: boolean
}) {
  const [mode, setMode] = useState<'manual' | 'auto' | 'full'>('auto')
  return (
    <Opens>
      {(open, set) => (
        <ConversationDetailsDialog
          open={open}
          onOpenChange={set}
          onSave={async (draft) => {
            if (props.fail) throw new Error('The engine did not answer.')
            console.info('saved', JSON.stringify(draft))
          }}
          projects={PROJECTS}
          agentSwitch
          initialSection={props.section}
          sideChat={props.sideChat}
          permissions={{ mode, onChange: async (next) => setMode(next) }}
          conversation={{
            title: 'Webhook retries',
            description: 'Backoff with jitter for failed deliveries, then a PR',
            descriptionBy: 'agent',
            descriptionAtMs: NOW - 2 * MINUTE,
            projectId: 'prj_web',
            model: 'claude-code::claude-opus-5-5',
            sessionMetadata: {
              description_history: [
                {
                  text: 'Mapping every webhook sender',
                  by: 'agent',
                  at_ms: NOW - 9 * MINUTE,
                },
                {
                  text: 'Reading the delivery code',
                  by: 'user',
                  at_ms: NOW - 11 * MINUTE,
                },
              ],
            },
          }}
        />
      )}
    </Opens>
  )
}

const acpDialog = (
  <Opens>
    {(open, set) => (
      <AcpSignInDialog
        target={codex}
        open={open}
        onOpenChange={set}
        onEnded={noop}
      />
    )}
  </Opens>
)
const claudeDialog = (isGlobal = false) => (
  <Opens>
    {(open, set) => (
      <ClaudeSignInDialog
        target={open ? target : null}
        onOpenChange={set}
        globalName="Work"
        globalWeek={64}
        isGlobal={isGlobal}
        onMakeGlobal={noop}
      />
    )}
  </Opens>
)

const place = {
  project: { name: 'Acme API', color: 'blue' as const },
  onProject: noop,
  folder: '/Users/acme/Projects/acme-api',
  folderChange: { onChange: noop },
  branch: 'feat/retry-policy',
  harness: catalog.harnesses.find(({ id }) => id === 'claude-code') ?? null,
  agent: 'Reviewer',
  onAgent: noop,
  compacts: 'At 400k tokens',
  onCompacts: noop,
  onDetails: noop,
}

const SCENES: Record<string, () => ReactNode> = {
  place: () => (
    <Opens>
      {(open, set) => <PlaceSheet open={open} onOpenChange={set} {...place} />}
    </Opens>
  ),
  'place-none': () => (
    <Opens>
      {(open, set) => (
        <PlaceSheet
          open={open}
          onOpenChange={set}
          {...place}
          project={null}
          folder={null}
          branch={null}
          agent={null}
        />
      )}
    </Opens>
  ),
  harness: () => <Harnesses value="iii" />,
  'harness-movable': () => <Harnesses value="claude-code" />,
  'harness-started': () => <Harnesses value="claude-code" started />,
  'acp-starting': () => acpDialog,
  'acp-choose': () => acpDialog,
  'acp-code': () => acpDialog,
  'acp-terminal': () => acpDialog,
  'acp-checking': () => acpDialog,
  'acp-done': () => acpDialog,
  'acp-failed': () => acpDialog,
  'acp-cancelled': () => acpDialog,
  'claude-starting': () => claudeDialog(),
  'claude-code': () => claudeDialog(),
  'claude-rejected': () => claudeDialog(),
  'claude-checking': () => claudeDialog(),
  'claude-done': () => claudeDialog(),
  'claude-failed': () => claudeDialog(),
  accounts: () => (
    <Opens>
      {(open, set) => <ClaudeAccountsDialog open={open} onOpenChange={set} />}
    </Opens>
  ),
  'accounts-projects': () => (
    <Opens>
      {(open, set) => (
        <ClaudeAccountsDialog
          open={open}
          onOpenChange={set}
          initialTab="projects"
        />
      )}
    </Opens>
  ),
  'accounts-gate': () => <ClaudeAccountsDialog open onOpenChange={noop} />,
  'account-add': () => (
    <AddAccountDialog
      open
      onOpenChange={noop}
      accounts={usage.claude?.accounts ?? []}
      onAdded={noop}
    />
  ),
  'account-rename': () => (
    <RenameAccountDialog
      account={account('personal')}
      accounts={usage.claude?.accounts ?? []}
      onClose={noop}
    />
  ),
  'account-color': () => (
    <AccountColorDialog account={account('personal')} onClose={noop} />
  ),
  'account-remove': () => (
    <RemoveAccountDialog account={account('personal')} onClose={noop} />
  ),
  agents: () => <Agents />,
  'agents-locked': () => <Agents locked />,
  details: () => <Details />,
  'details-account': () => <Details section="account" />,
  'details-autocompact': () => <Details section="autocompact" />,
  'details-side': () => <Details sideChat />,
  'details-fail': () => <Details fail />,
  autocompact: () => (
    <Opens>
      {(open, set) => <AutocompactDialog open={open} onOpenChange={set} />}
    </Opens>
  ),
}

function Page() {
  const show = SCENES[scene]
  useEffect(() => {
    Object.assign(window, {
      __PHONE_HARNESS__: {
        scene,
        scenes: Object.keys(SCENES),
        asked: () => engine.asked(),
      },
    })
  }, [])
  return (
    <main className="flex min-h-dvh flex-col justify-end gap-3 p-4">
      <p className="text-sm text-ink-faint">{scene}</p>
      {show ? (
        show()
      ) : (
        <ul>
          {Object.keys(SCENES).map((name) => (
            <li key={name}>
              <a href={`?scene=${name}`}>{name}</a>
            </li>
          ))}
        </ul>
      )}
    </main>
  )
}

const root = document.getElementById('root')
if (!root) throw new Error('missing #root container')
createRoot(root).render(
  <QueryClientProvider client={new QueryClient()}>
    <TooltipProvider>
      <Page />
    </TooltipProvider>
  </QueryClientProvider>,
)
