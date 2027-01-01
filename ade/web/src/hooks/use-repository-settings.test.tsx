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
  isListed: true,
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
    loaded: mocks.isListed,
  }),
}))

interface Command {
  cwd?: string
  path?: string
}

let root: Root
let queries: QueryClient
let choice: RepositoryChoice
function Shown({ scope }: { scope: string }) {
  choice = useRepositorySettings('github.com', scope)
  return null
}
const show = async (scope: string) => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Shown scope={scope} />
      </QueryClientProvider>,
    ),
  )
  await settled(queries)
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.settings = { repositories: { merge_method: 'merge' } }
  mocks.projects = [{ id: 'p1', folders: ['/ferry'] }]
  mocks.isListed = true
  mocks.caps = { loaded: true, chatSettings: true, projects: true }
  mocks.call
    .mockReset()
    .mockImplementation(async (name: string, { cwd, path }: Command) => {
      const folder = cwd ?? path ?? ''
      if (folder === '/away') throw new Error('Nobody runs commands here.')
      if (name === 'shell::exec') {
        if (folder === '/gone')
          throw new Error(
            'S211: cwd not found: /gone: No such file or directory (os error 2)',
          )
        const below: Record<string, string> = {
          '/work': './api/.git\n./web/.git\n',
          '/alone': './.git\n./vendor/ferry/.git\n',
        }
        return { exit_code: 0, stdout: below[folder] ?? '' }
      }
      if (folder === '/gone')
        throw new Error('S211: /gone: not found or not accessible')
      if (folder === '/odd') throw new Error('GIT_FAILED: git ended with 128')
      if (folder === '/work' || folder === '/alone')
        return { repository: null, host: null, remotes: [] }
      const repository = `Quay/${folder.split('/').at(-1)}`
      const origin = { repository, host: 'github.com' }
      if (folder === '/old/tides') return origin
      const upstream = { repository: 'Quay/Ferry', host: 'github.com' }
      const own = { repository: 'mira/ferry', host: 'github.com' }
      if (folder === '/fork') return { ...own, remotes: [own, upstream] }
      return { ...origin, remotes: [origin] }
    })
  queries = new QueryClient()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  queries.clear()
  vi.unstubAllGlobals()
})

it('is the setting for all, and looks into no folder, while no project differs', async () => {
  await show('quay/ferry')
  expect(choice.settings?.merge_method).toBe('merge')
  expect(mocks.call).not.toHaveBeenCalled()
})

const squash = { repositories: { merge_method: 'squash' } }
const rebase = { repositories: { merge_method: 'rebase' } }

it('is the choice of the project that has a checkout of it', async () => {
  mocks.projects = [
    { id: 'p1', folders: ['/other'] },
    { id: 'p2', folders: ['/gone', '/ferry'], ...rebase },
  ]
  await show('quay/ferry')
  expect(choice.settings?.merge_method).toBe('rebase')
  await show('quay/tides')
  expect(choice.settings?.merge_method).toBe('merge')
  // Only where a project says something of its own.
  expect(mocks.call.mock.calls.map(([, { path }]) => path)).not.toContain(
    '/other',
  )
})

it('finds the checkouts below a folder that is none', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/work'], ...rebase }]
  await show('quay/web')
  expect(choice.settings?.merge_method).toBe('rebase')
})

it('knows a fork by the repository it comes from, and asks for no address', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/fork'], ...rebase }]
  await show('quay/ferry')
  expect(choice.settings?.merge_method).toBe('rebase')
  await show('mira/ferry')
  expect(choice.settings?.merge_method).toBe('rebase')
  expect(mocks.call.mock.calls.map(([name]) => name)).toEqual([
    'shell::scm::repository',
  ])
})

it('goes by origin where the worker doesn’t tell the others', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/old/tides'], ...rebase }]
  await show('quay/tides')
  expect(choice.settings?.merge_method).toBe('rebase')
})

it('takes nothing inside of a repository for the project’s own', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/alone'], ...rebase }]
  await show('quay/ferry')
  expect(choice.settings?.merge_method).toBe('merge')
  expect(choice.isUnsure).toBe(false)
})

it('is the setting for all where two projects don’t agree', async () => {
  mocks.projects = [
    { id: 'p1', folders: ['/a/ferry'], ...rebase },
    { id: 'p2', folders: ['/b/ferry'], ...squash },
  ]
  await show('quay/ferry')
  expect(choice.settings?.merge_method).toBe('merge')
})

it('says that it isn’t sure when nobody could look, and asks again', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/away'], ...rebase }]
  await show('quay/ferry')
  expect(choice).toEqual({
    settings: { merge_method: 'merge', remove_agent_credits: true },
    isReading: false,
    isUnsure: true,
  })
  mocks.projects = [{ id: 'p1', folders: ['/away', '/tides'], ...rebase }]
  await show('quay/ferry')
  expect(choice.isUnsure).toBe(true)
  await show('quay/tides')
  expect(choice.isUnsure).toBe(false)
  expect(choice.settings?.merge_method).toBe('rebase')
  // A folder that is gone is no reason to doubt.
  mocks.projects = [{ id: 'p1', folders: ['/gone'], ...rebase }]
  await show('quay/ferry')
  expect(choice.isUnsure).toBe(false)
})

it('isn’t sure where git can’t read a checkout', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/odd'], ...rebase }]
  await show('quay/ferry')
  expect(choice.isUnsure).toBe(true)
})

it('knows nothing on a harness without these settings', async () => {
  mocks.settings = {}
  await show('quay/ferry')
  const none = { settings: null, isReading: false, isUnsure: false }
  expect(choice).toEqual(none)
  mocks.settings = null
  mocks.caps = { loaded: true, chatSettings: false, projects: false }
  await show('quay/ferry')
  expect(choice).toEqual(none)
})

it.each([
  ['the engine', () => (mocks.caps = { loaded: false })],
  ['the settings', () => (mocks.settings = null)],
  ['the projects', () => (mocks.isListed = false)],
])('waits for %s, but not for good', async (_, away) => {
  vi.useFakeTimers()
  away()
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Shown scope="quay/ferry" />
      </QueryClientProvider>,
    ),
  )
  expect(choice).toMatchObject({ isReading: true, isUnsure: false })
  await act(() => vi.advanceTimersByTimeAsync(5_000))
  expect(choice).toMatchObject({ isReading: false, isUnsure: true })
  vi.useRealTimers()
})
