import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { WorkersConfigurationRoute } from '@/hooks/use-hash-route'
import type { UiAssetsStatus } from '@/lib/ui-slots'
import { Configuration } from '.'
import { searchSettings } from './lib/settings-search'
import type { ConfigurationSchemaView } from './tabs/WorkersTab/api'

const harness = vi.hoisted(() => ({
  narrow: false,
  assetsStatus: 'ready' as UiAssetsStatus,
  pagesOff: false,
  entries: [
    {
      id: 'browser',
      name: 'Browser',
      description: 'Browser sessions and automation.',
      schema: { type: 'object' },
    },
    {
      id: 'database',
      name: 'Database',
      description: 'Database connections.',
      schema: { type: 'object' },
    },
  ] as ConfigurationSchemaView[],
  route: {
    open: false,
    configurationId: null,
    fieldPath: [],
  } as WorkersConfigurationRoute,
  formIds: ['browser', 'database'],
  navigateWorker: vi.fn(),
}))

vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => undefined, harness.narrow],
}))

vi.mock('@/hooks/use-hash-route', () => ({
  ENGINES_SETTINGS_HASH: '#/configuration/engines',
  hashForWorkersConfiguration: (id: string) => `#/configuration/${id}`,
  replaceHash: vi.fn(),
  useWorkersConfigurationRoute: () => [
    harness.route,
    harness.navigateWorker,
    vi.fn(),
  ],
}))

vi.mock('@/lib/ui-slots', async (original) => ({
  WORKER_PAGES_OFF: (await original<typeof import('@/lib/ui-slots')>())
    .WORKER_PAGES_OFF,
  useExtConfigForms: () =>
    harness.formIds.map((configurationId) => ({ configurationId })),
  useUiAssetsStatus: () => harness.assetsStatus,
  useWorkerPagesOff: () => harness.pagesOff,
}))

vi.mock('./lib/settings-search', { spy: true })

vi.mock('./tabs/WorkersTab/hooks', () => ({
  useConfigurationsList: () => ({
    data: harness.entries,
    isLoading: false,
    isError: false,
    error: null,
  }),
  useWorkerRegistryReactivity: () => undefined,
}))

vi.mock('./tabs/ConsoleSettingsTab', () => ({
  ConsoleSettingsTab: () => <div data-testid="general-settings" />,
}))

vi.mock('./tabs/EnginesTab', () => ({
  EnginesTab: () => <div data-testid="engines" />,
}))

vi.mock('./tabs/WorkersTab/WorkerEditor', () => ({
  WorkerEditor: ({ entry }: { entry: { id: string } }) => (
    <div data-testid="worker-editor" data-worker-id={entry.id} />
  ),
}))

const KNOWN_WORKER_CONFIGURATION_IDS = [
  'a2ui',
  'approval-gate',
  'bridge',
  'browser',
  'canvas',
  'claude-code',
  'code-runner',
  'codex',
  'computer',
  'console',
  'context-manager',
  'cron',
  'cursor',
  'database',
  'devin',
  'document',
  'editor',
  'email',
  'fp',
  'github',
  'grok',
  'harness',
  'http',
  'iii-directory',
  'llm-router',
  'memory',
  'memory-consolidate',
  'opencode',
  'openwiki',
  'pdf',
  'pi',
  'provider-xai',
  'pubsub',
  'queue',
  'rbac-proxy',
  'sandbox-code-runner',
  'security-scan',
  'session-manager',
  'shell',
  'slack',
  'state',
  'storage',
  'tailscale',
  'telegram-bot',
  'vscode',
  'web',
  'workflow',
  'worktree',
] as const

function renderConfiguration() {
  return renderToStaticMarkup(
    <Configuration
      theme="dark"
      onThemeChange={vi.fn()}
      onDirtyChange={vi.fn()}
      tryNavigate={(action) => {
        action()
        return true
      }}
    />,
  )
}

function sidebarIndex() {
  const index = vi.mocked(searchSettings).mock.lastCall?.[0]
  if (!index) throw new Error('Missing settings index')
  return index
}

describe('Configuration settings workspace', () => {
  beforeEach(() => {
    vi.mocked(searchSettings).mockClear()
    harness.narrow = false
    harness.assetsStatus = 'ready'
    harness.pagesOff = false
    harness.entries = [
      {
        id: 'browser',
        name: 'Browser',
        description: 'Browser sessions and automation.',
        schema: { type: 'object' },
      },
      {
        id: 'database',
        name: 'Database',
        description: 'Database connections.',
        schema: { type: 'object' },
      },
    ]
    harness.route = {
      open: false,
      configurationId: null,
      fieldPath: [],
    }
    harness.formIds = ['browser', 'database']
    harness.navigateWorker.mockClear()
  })

  it('shows General and the worker entries in the desktop sidebar', () => {
    const html = renderConfiguration()

    expect(html).toContain('data-testid="general-settings"')
    expect(html).toContain('Browser')
    expect(html).toContain('Database')
    expect(html).toContain('aria-current="page"')
  })

  it('shows Engines as a page beside General, and finds it', () => {
    harness.route = {
      open: false,
      configurationId: null,
      fieldPath: [],
      engines: true,
    }
    const html = renderConfiguration()
    expect(html).toContain('data-testid="engines"')
    expect(html).not.toContain('data-testid="general-settings"')
    expect(html.match(/aria-current="page"/g)).toHaveLength(1)
    const [result] = searchSettings(sidebarIndex(), 'access token')
    expect(result.doc.name).toBe('Engines')
  })

  it('lists and finds an entry without offering links to fields it cannot edit', () => {
    harness.formIds = ['browser']
    harness.entries[1].schema = {
      type: 'object',
      properties: { pool_size: { type: 'integer', title: 'Pool size' } },
    }
    const html = renderConfiguration()
    expect(html).toContain('Browser')
    expect(html).toContain('Database')
    const index = sidebarIndex()
    expect(searchSettings(index, 'database')[0].doc.id).toBe('database')
    expect(searchSettings(index, 'pool size')).toEqual([])

    harness.formIds = ['database']
    renderConfiguration()
    const [result] = searchSettings(sidebarIndex(), 'pool size')
    expect(result.doc.id).toBe('database')
    expect(result.fields[0].field.path).toEqual(['pool_size'])
  })

  it('shows a notice instead of mounting the value editor until a form registers', () => {
    harness.formIds = []
    harness.route = { open: true, configurationId: 'database', fieldPath: [] }
    harness.assetsStatus = 'loading'
    expect(renderConfiguration()).not.toContain('No settings form')

    harness.assetsStatus = 'ready'
    const html = renderConfiguration()
    expect(html).toContain('No settings form')
    expect(html).toContain('Database connections.')
    expect(html).not.toContain('data-testid="worker-editor"')

    harness.formIds = ['database']
    expect(renderConfiguration()).toContain('data-worker-id="database"')
  })

  it('says a form is missing because worker pages are off on this engine', () => {
    harness.formIds = []
    harness.pagesOff = true
    harness.route = { open: true, configurationId: 'database', fieldPath: [] }

    const html = renderConfiguration()
    expect(html).toContain('Worker pages are off on this engine')
    expect(html).toContain('Trust this engine')
    expect(html).not.toContain('No settings form')
  })

  it('explains when the ADE cannot load worker interfaces', () => {
    harness.formIds = []
    harness.assetsStatus = 'unavailable'
    harness.route = { open: true, configurationId: 'database', fieldPath: [] }

    const html = renderConfiguration()
    expect(html).toContain('Worker interfaces unavailable')
    expect(html).toContain('Database connections.')
    expect(html).not.toContain('No settings form')
    expect(html).not.toContain('data-testid="worker-editor"')
  })

  it('keeps the narrow back button on a named instance without its family form', () => {
    harness.narrow = true
    harness.entries = [
      {
        id: 'team-voice',
        name: 'Voice',
        description: 'Speech to text.',
        metadata: { ui_form: 'voice' },
        schema: null,
      },
    ]
    harness.route = { open: true, configurationId: 'voice', fieldPath: [] }
    const html = renderConfiguration()
    expect(html).toContain('No settings form')
    expect(html).toContain('Speech to text.')
    expect(html).toContain('>Settings</button>')
    expect(html).not.toContain('data-testid="worker-editor"')
  })

  it('renders the route-selected worker with the shared editor shell', () => {
    harness.route = {
      open: true,
      configurationId: 'browser',
      fieldPath: [],
    }

    const html = renderConfiguration()

    expect(html).toContain('data-testid="worker-editor"')
    expect(html).toContain('data-worker-id="browser"')
    expect(html).not.toContain('data-testid="general-settings"')
  })

  it('opens a stack-named entry from its form family (All settings on a worker page)', () => {
    // A compose stack names the entry `<stack>-voice`; the voice page asks
    // for `voice`, its form family.
    harness.entries = [
      {
        id: 'hangzhou-voice',
        name: 'Voice',
        description: 'Speech to text.',
        schema: { type: 'object' },
        metadata: { ui_form: 'voice' },
      },
    ]
    harness.formIds = ['voice']
    harness.route = { open: true, configurationId: 'voice', fieldPath: [] }

    const html = renderConfiguration()

    expect(html).toContain('data-worker-id="hangzhou-voice"')
    expect(html).not.toContain('Worker settings unavailable')
  })

  it('leaves a family with two live instances unresolved', () => {
    harness.entries = ['alpha-voice', 'beta-voice'].map((id) => ({
      id,
      name: 'Voice',
      description: 'Speech to text.',
      schema: { type: 'object' },
      metadata: { ui_form: 'voice' },
    }))
    harness.formIds = ['voice']
    harness.route = { open: true, configurationId: 'voice', fieldPath: [] }

    const html = renderConfiguration()

    expect(html).not.toContain('data-testid="worker-editor"')
    expect(html).toContain('Worker settings unavailable')
  })

  it('uses the worker root route as the narrow navigation landing page', () => {
    harness.narrow = true
    harness.route = {
      open: true,
      configurationId: null,
      fieldPath: [],
    }

    const html = renderConfiguration()

    expect(html).toContain('aria-label="Settings navigation"')
    expect(html).not.toContain('<main')
  })

  it('keeps an unrelated registration at a format id reachable by its exact route', () => {
    const id = 'console-date-format'
    harness.entries = [
      {
        id,
        name: 'Voice',
        description: 'Speech to text.',
        schema: null,
        metadata: { ui_form: 'voice' },
      },
    ]
    harness.formIds = ['voice']
    harness.route = { open: true, configurationId: id, fieldPath: [] }
    expect(renderConfiguration()).toContain(
      'data-worker-id="console-date-format"',
    )
  })

  it('omits Console-owned persistence records from the worker catalog', () => {
    harness.entries = [
      {
        id: 'console-clock-format',
        name: 'Time format',
        description: 'Display preference.',
        schema: null,
        metadata: { iii_console: 'date-time' },
      },
      {
        id: 'coder',
        name: 'Coder tombstone',
        description: 'Internal migration record.',
        schema: { type: 'object' },
      },
      {
        id: 'shell-ui',
        name: 'Shell UI state',
        description: 'Internal per-tab persistence.',
        schema: { type: 'object' },
      },
    ]

    const html = renderConfiguration()

    expect(html).toContain('No worker settings are registered.')
    expect(html).not.toContain('Coder tombstone')
    expect(html).not.toContain('Shell UI state')
    expect(searchSettings(sidebarIndex(), 'tombstone')).toEqual([])
  })

  it('assigns an intentional icon to every known worker configuration', () => {
    harness.formIds = [...KNOWN_WORKER_CONFIGURATION_IDS]
    harness.entries = KNOWN_WORKER_CONFIGURATION_IDS.map((id) => ({
      id,
      name: id,
      description: `${id} settings`,
      schema: { type: 'object' },
    }))

    const html = renderConfiguration()

    expect(html).not.toContain('data-iii-icon="box"')
    expect(html).toContain('data-iii-icon="layout-template"')
    expect(html).toContain('data-iii-icon="workflow"')
  })

  it('keeps the family identity while distinguishing named instances', () => {
    harness.entries = [
      {
        id: 'browser-team-a',
        name: 'Browser',
        description: 'Team A browser sessions.',
        schema: { type: 'object' },
        metadata: { ui_form: 'browser' },
      },
    ]

    const html = renderConfiguration()

    expect(html).toContain('Browser · browser-team-a')
    expect(html).toContain('data-iii-icon="globe"')
    expect(html).not.toContain('data-iii-icon="box"')
  })
})
