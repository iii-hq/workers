// @vitest-environment jsdom
import {
  focusManager,
  QueryClient,
  QueryClientProvider,
} from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ItemOpener } from '@/components/ItemOpener'
import { Markdown } from '@/lib/markdown'
import { openItemHere, WhenItemOpens } from '@/lib/open-item'
import { settled } from './api/settled.fixtures'
import { useWanted } from './beside'

const mocks = vi.hoisted(() => ({
  screen: vi.fn(),
  problem: null as object | null,
  accounts: vi.fn(),
}))
vi.mock('@/lib/panel-context', () => ({ requestScreenOpen: mocks.screen }))
vi.mock('@/hooks/use-workers-changed', () => ({ useWorkersChanged: () => {} }))
vi.mock('./api/calls', async (original) => ({
  ...(await original<typeof import('./api/calls')>()),
  findItemWorkers: async () => ['harbor'],
  callWorker: async () => {
    mocks.accounts()
    const source = {
      id: '1',
      provider: 'github',
      name: 'Harbor',
      host: 'code.example',
      kinds: ['pull_request', 'issue'],
      states: [],
      filters: [],
      sorts: [],
      problem: mocks.problem,
    }
    return { sources: [source] }
  },
}))

const ADDRESS = 'https://code.example/quay/tide/pull/12'
const ITEM = {
  worker: 'harbor',
  id: 'pull_request:code.example/quay/tide#12',
  url: ADDRESS,
}

let root: Root
let queries: QueryClient
const opened = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.screen.mockClear()
  mocks.accounts.mockClear()
  mocks.problem = null
  opened.mockClear()
  localStorage.clear()
  queries = new QueryClient()
  root = createRoot(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  queries.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function Page({ visible = true }: { visible?: boolean }) {
  useWanted('pull_request', visible, opened)
  return null
}
/** A link in a chat: what asks for the accounts, and what is clicked. */
const Link = ({ to = ADDRESS }: { to?: string }) => (
  <Markdown>{`[it](${to})`}</Markdown>
)
const show = async (page: React.ReactNode = null) => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemOpener />
        {page}
        <Link />
      </QueryClientProvider>,
    ),
  )
  // It is loaded when the first link shows.
  await vi.waitFor(() => expect(mocks.accounts).toHaveBeenCalled())
  await settled(queries)
}

it('reads no account before something shows that can be opened', async () => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemOpener />
      </QueryClientProvider>,
    ),
  )
  await settled(queries)
  expect(mocks.accounts).not.toHaveBeenCalled()
  expect(openItemHere(ADDRESS)).toBe(false)
})

it('opens a pull request on a page that is there, once', async () => {
  await show(<Page />)
  expect(openItemHere(ADDRESS)).toBe(true)
  expect(opened.mock.calls).toEqual([[ITEM]])
  expect(mocks.screen).toHaveBeenCalledWith({ screen: 'pull-requests' })
})

it('waits for a page that has to be opened first, but not for long', async () => {
  await show(<Page visible={false} />)
  expect(openItemHere(ADDRESS)).toBe(true)
  expect(opened).not.toHaveBeenCalled()
  await show(<Page />)
  expect(opened.mock.calls).toEqual([[ITEM]])

  await show()
  openItemHere(ADDRESS)
  const later = Date.now() + 5 * 60_000
  vi.spyOn(Date, 'now').mockReturnValue(later)
  await show(<Page />)
  expect(opened).toHaveBeenCalledTimes(1)
  vi.restoreAllMocks()
})

it('leaves to the website what the page can’t show', async () => {
  await show()
  expect(openItemHere('https://other.example/quay/tide/pull/12')).toBe(false)
  expect(openItemHere('https://code.example/quay/tide')).toBe(false)
  // A comment or a file in it: only the website goes right there.
  expect(openItemHere(`${ADDRESS}#issuecomment-5`)).toBe(false)
  expect(openItemHere(`${ADDRESS}/files`)).toBe(false)
  mocks.problem = { code: 'not_signed_in', message: 'Sign in.' }
  await act(() => queries.invalidateQueries())
  await settled(queries)
  expect(openItemHere(ADDRESS)).toBe(false)
  expect(mocks.screen).not.toHaveBeenCalled()
})

it('leaves it all to the website when somebody wants that', async () => {
  await show()
  localStorage.setItem('iii::open-items', '{"openItemsHere":false}')
  expect(openItemHere(ADDRESS)).toBe(false)
})

it('opens an issue on the page of issues', async () => {
  await show()
  const issue = 'https://code.example/quay/tide/issues/7'
  expect(openItemHere(issue)).toBe(true)
  expect(mocks.screen).toHaveBeenCalledWith({ screen: 'issues' })
})

it('tells what lies above the page, only when its link opens here', async () => {
  const drawer = vi.fn()
  const host = document.createElement('div')
  root = createRoot(host)
  const far = 'https://other.example/quay/tide/pull/12'
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemOpener />
        <WhenItemOpens value={drawer}>
          <Link to={far} />
          <Link />
        </WhenItemOpens>
      </QueryClientProvider>,
    ),
  )
  await vi.waitFor(() => expect(mocks.accounts).toHaveBeenCalled())
  await settled(queries)
  const [elsewhere, here] = host.querySelectorAll('a')
  const click = (link: Element) =>
    act(async () => {
      const init = { bubbles: true, cancelable: true }
      link.dispatchEvent(new MouseEvent('click', init))
    })
  document.body.append(host)
  await click(elsewhere)
  expect(drawer).not.toHaveBeenCalled()
  await click(here)
  expect(drawer).toHaveBeenCalledTimes(1)
  host.remove()
})

it('notices it when somebody has signed in elsewhere and comes back', async () => {
  mocks.problem = { code: 'not_signed_in', message: 'Sign in.' }
  await show()
  expect(openItemHere(ADDRESS)).toBe(false)
  mocks.problem = null
  const later = Date.now() + 20_000
  vi.spyOn(Date, 'now').mockReturnValue(later)
  await act(async () => {
    focusManager.setFocused(false)
    focusManager.setFocused(true)
  })
  await settled(queries)
  expect(openItemHere(ADDRESS)).toBe(true)
  focusManager.setFocused(undefined)
  vi.restoreAllMocks()
})
