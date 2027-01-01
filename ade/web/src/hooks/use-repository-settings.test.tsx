// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { settled } from '@/pages/Items/api/settled.fixtures'
import {
  type RepositoryChoice,
  useRepositorySettings,
} from './use-repository-settings'

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  settings: {} as object | null,
  projects: [] as object[],
  revision: 1,
  isListed: true,
  listError: null as string | null,
  caps: {} as object,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))
vi.mock('@/lib/chat-capabilities', () => ({
  useChatCapabilities: () => mocks.caps,
}))
vi.mock('./use-chat-settings', () => ({
  useChatSettings: () => ({ settings: mocks.settings }),
}))
vi.mock('./use-chat-projects', () => ({
  useChatProjects: () => ({
    projects: mocks.projects,
    revision: mocks.revision,
    loaded: mocks.isListed,
    error: mocks.listError,
  }),
}))

const all = { merge_method: 'merge', remove_agent_credits: true }
const own = { merge_method: 'rebase', remove_agent_credits: false }
const project = { id: 'p1', folders: ['/work'], repositories: own }

let root: Root
let queries: QueryClient
let choice: RepositoryChoice
function Shown({ host, scope }: { host: string; scope: string }) {
  choice = useRepositorySettings(host, scope)
  return null
}

async function render(scope = 'quay/ferry', host = 'github.com') {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Shown host={host} scope={scope} />
      </QueryClientProvider>,
    ),
  )
}

async function show(scope?: string, host?: string) {
  await render(scope, host)
  await settled(queries)
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.settings = { repositories: all }
  mocks.projects = [project]
  mocks.revision = 1
  mocks.isListed = true
  mocks.listError = null
  mocks.caps = { loaded: true, chatSettings: true, projects: true }
  mocks.call.mockReset().mockResolvedValue(own)
  queries = new QueryClient()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  queries.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('uses Chat immediately when no project has its own settings', async () => {
  mocks.projects = [{ ...project, repositories: { merge_method: null } }]
  await render()
  expect(choice).toEqual({ settings: all, isReading: false, isUnsure: false })
  expect(mocks.call).not.toHaveBeenCalled()
})

it('uses the harness answer for the full host and repository', async () => {
  const answer = { merge_method: null, remove_agent_credits: false }
  mocks.call.mockResolvedValue({
    ...answer,
    project: { id: 'p1', name: 'App' },
  })
  await show('team/sub/engine', 'git.example.com:8443')
  expect(choice).toEqual({
    settings: answer,
    isReading: false,
    isUnsure: false,
  })
  expect(mocks.call).toHaveBeenCalledWith(
    'harness::repositories::settings',
    { host: 'git.example.com:8443', repository: 'team/sub/engine' },
    { timeoutMs: 5_000 },
  )
})

it('keeps the answer for each repository and host separate', async () => {
  await show()
  expect(choice.settings).toEqual(own)
  mocks.call.mockResolvedValue(all)
  await show('quay/tides')
  expect(choice.settings).toEqual(all)
  await show('quay/ferry', 'gitlab.com')
  expect(choice.settings).toEqual(all)
})

it('reads again when folders, overrides or Chat settings change', async () => {
  await show()
  expect(choice.settings).toEqual(own)
  mocks.projects = [{ ...project, folders: ['/other'] }]
  mocks.revision++
  mocks.call.mockResolvedValue(all)
  await show()
  expect(choice.settings).toEqual(all)

  const squash = { ...all, merge_method: 'squash' }
  mocks.projects = [
    { ...mocks.projects[0], repositories: { merge_method: 'squash' } },
  ]
  mocks.revision++
  mocks.call.mockResolvedValue(squash)
  await show()
  expect(choice.settings).toEqual(squash)

  const keep = { ...all, remove_agent_credits: false }
  mocks.settings = { repositories: keep }
  mocks.call.mockResolvedValue({ ...squash, remove_agent_credits: false })
  await show()
  expect(choice.settings?.remove_agent_credits).toBe(false)

  mocks.projects = []
  await render()
  expect(choice).toEqual({ settings: keep, isReading: false, isUnsure: false })
})

it.each([
  'repository_settings_unavailable',
  'function_not_found',
  'connection lost',
])('falls back to Chat with a warning on %s', async (problem) => {
  mocks.call.mockRejectedValue(new Error(problem))
  await show()
  expect(choice).toEqual({ settings: all, isReading: false, isUnsure: true })
})

it('does not take a partial answer for the merge settings', async () => {
  mocks.call.mockResolvedValue({ merge_method: 'squash' })
  await show()
  expect(choice).toEqual({ settings: all, isReading: false, isUnsure: true })
})

it('warns when the project list could not be read', async () => {
  mocks.projects = []
  mocks.listError = 'offline'
  await show()
  expect(choice).toEqual({ settings: all, isReading: false, isUnsure: true })
})

it('knows nothing on a harness without these settings', async () => {
  mocks.settings = {}
  await show()
  const none = { settings: null, isReading: false, isUnsure: false }
  expect(choice).toEqual(none)
  mocks.settings = null
  mocks.caps = { loaded: true, chatSettings: false, projects: false }
  await show()
  expect(choice).toEqual(none)
  expect(mocks.call).not.toHaveBeenCalled()
})

it.each([
  ['the engine', () => (mocks.caps = { loaded: false })],
  ['the settings', () => (mocks.settings = null)],
  ['the projects', () => (mocks.isListed = false)],
  ['the harness', () => mocks.call.mockReturnValue(new Promise(() => {}))],
])('waits five seconds for %s', async (_, away) => {
  vi.useFakeTimers()
  away()
  await render()
  await act(() => vi.advanceTimersByTimeAsync(4_999))
  expect(choice).toMatchObject({ isReading: true, isUnsure: false })
  await act(() => vi.advanceTimersByTimeAsync(1))
  expect(choice).toEqual({
    settings: mocks.settings ? all : null,
    isReading: false,
    isUnsure: true,
  })
})
