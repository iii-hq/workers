// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { settled } from '@/pages/Items/api/settled.fixtures'
import { useWritingScope } from './use-writing-scope'

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  projects: [] as object[],
  loaded: true,
  error: null as string | null,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: mocks.call }),
}))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))
vi.mock('@/lib/chat-capabilities', () => ({
  useChatCapabilities: () => ({ loaded: true, projects: true }),
}))
vi.mock('./use-chat-projects', () => ({
  useChatProjects: () => ({
    projects: mocks.projects,
    loaded: mocks.loaded,
    error: mocks.error,
  }),
}))

let root: Root
let queries: QueryClient
let found: ReturnType<typeof useWritingScope>
function Shown({ scope, isWanted }: { scope: string; isWanted: boolean }) {
  found = useWritingScope('github.com', scope, isWanted)
  return null
}
const show = async (scope = 'quay/ferry', isWanted = true) => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Shown scope={scope} isWanted={isWanted} />
      </QueryClientProvider>,
    ),
  )
  await settled(queries)
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.projects = [{ id: 'p1', folders: ['/ferry'] }]
  mocks.loaded = true
  mocks.error = null
  mocks.call
    .mockReset()
    .mockImplementation(
      async (
        name: string,
        { cwd, path }: { cwd?: string; path?: string },
      ): Promise<object> => {
        const folder = cwd ?? path ?? ''
        if (folder === '/away') throw new Error('Nobody runs commands here.')
        const isSeveral = ['/many', '/some', '/shut'].includes(folder)
        if (name === 'shell::exec') {
          if (folder === '/closed')
            throw new Error('S211: cwd not found: /closed: Permission denied')
          const count = folder === '/many' ? 41 : folder === '/some' ? 40 : 2
          const below = Array.from({ length: count }, (_, n) => `./${n}/.git\n`)
          return { exit_code: 0, stdout: isSeveral ? below.join('') : '' }
        }
        if (folder === '/odd') throw new Error('GIT_FAILED: git ended with 128')
        if (folder === '/slow') throw new Error('GIT_FAILED: git took too long')
        // One that is there, and can't be entered.
        if (folder === '/closed' || folder === '/shut/1')
          throw new Error(`S211: ${folder}: not found or not accessible`)
        if (isSeveral) return { repository: null, host: null, remotes: [] }
        const repository = `Quay/${folder.slice(1)}`
        const origin = { repository, host: 'github.com' }
        return { ...origin, remotes: [origin] }
      },
    )
  queries = new QueryClient()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  queries.clear()
  vi.unstubAllGlobals()
})

it('is the project with a checkout of it, then the repository', async () => {
  await show()
  expect(found.scope).toEqual(['project:p1', 'repo:quay/ferry'])
  expect(await found.readScope()).toEqual(found.scope)
  await show('Quay/Tides')
  expect(await found.readScope()).toEqual(['repo:quay/tides'])
})

it('is no project when two have a checkout of it', async () => {
  mocks.projects = [
    { id: 'p1', folders: ['/ferry'] },
    { id: 'p2', folders: ['/ferry'] },
  ]
  await show()
  expect(await found.readScope()).toEqual(['repo:quay/ferry'])
})

it('reads no folder before somebody can write, nor for a project in Jira', async () => {
  await show('quay/ferry', false)
  await show('SHOP')
  expect(mocks.call).not.toHaveBeenCalled()
  expect(await found.readScope()).toEqual([])
})

it.each(['/away', '/odd', '/slow', '/closed', '/shut', '/many'])(
  'fails where %s can’t be read, unless the project is known anyway',
  async (folder) => {
    mocks.projects = [
      { id: 'p1', folders: ['/ferry'] },
      { id: 'p2', folders: [folder] },
    ]
    await show('quay/tides')
    expect(found.scope).toBeNull()
    // Too many are too many the next time as well.
    await expect(found.readScope()).rejects.toThrow(
      folder === '/many'
        ? /^Nothing was sent.*more than 40 checkouts.*own folder/
        : /^Nothing was sent.*Try again/,
    )
    await show()
    expect(found.scope).toEqual(['project:p1', 'repo:quay/ferry'])
    expect(await found.readScope()).toEqual(['project:p1', 'repo:quay/ferry'])
  },
)

it('knows a folder of up to forty checkouts whole', async () => {
  mocks.projects = [{ id: 'p1', folders: ['/some'] }]
  await show('quay/tides')
  expect(await found.readScope()).toEqual(['repo:quay/tides'])
})

it('fails while the projects aren’t known', async () => {
  mocks.loaded = false
  await show()
  expect(found.scope).toBeNull()
  await expect(found.readScope()).rejects.toThrow('Nothing was sent')
  mocks.loaded = true
  mocks.error = 'No answer.'
  await show()
  await expect(found.readScope()).rejects.toThrow('Nothing was sent')
})
