// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { WorkerSource } from '../api/queries'
import { settled } from '../api/settled.fixtures'
import type { Item, ListAnswer, ListRequest } from '../types'
import { ItemsList } from './ItemsList'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

type List = (request: ListRequest) => ListAnswer
const answers = vi.hoisted(
  () => ({}) as Record<string, (request: never) => unknown>,
)
const calls = vi.hoisted(() => [] as [string, string, object][])
vi.mock('../api/calls', async (original) => ({
  ...(await original<typeof import('../api/calls')>()),
  callWorker: async (worker: string, name: string, input: never) => {
    calls.push([worker, name, input])
    if (name !== 'list') throw new Error('no such function')
    return answers[worker](input)
  },
}))

const item = (key: string, more: Partial<Item> = {}): Item => ({
  id: `pull_request:git.example.com/quay/tide#${key}`,
  kind: 'pull_request',
  provider: 'made-up',
  host: 'git.example.com',
  scope: 'quay/tide',
  key,
  label: `#${key}`,
  url: `https://git.example.com/quay/tide/pull/${key}`,
  title: `Change ${key}`,
  state: { category: 'open' },
  created_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-02T10:00:00Z',
  ...more,
})
const answer = (more: Partial<ListAnswer> = {}): ListAnswer => ({
  items: [],
  problems: [],
  read_at: '2026-12-02T10:00:00Z',
  refresh_after_ms: 60_000,
  ...more,
})
const source = (
  worker: string,
  name: string,
  more: Partial<WorkerSource> = {},
): WorkerSource => ({
  worker,
  id: `${worker}:1`,
  provider: 'made-up',
  name,
  host: `${worker}.example.com`,
  account: 'mira',
  me: 'mira',
  kinds: ['pull_request'],
  states: ['open', 'closed', 'merged', 'all'],
  filters: ['author', 'labels', 'draft'],
  sorts: ['updated'],
  ...more,
})

let root: Root
let host: HTMLElement
let queries: QueryClient
const onSelect = vi.fn()

beforeEach(() => {
  localStorage.clear()
  calls.length = 0
  onSelect.mockClear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  queries = new QueryClient()
})
afterEach(() => {
  act(() => root.unmount())
  queries.clear()
  host.remove()
})

const settle = () => settled(queries)
async function show(
  lists: Record<string, List>,
  sources = [source('harbor', 'Harbor')],
  visible = true,
) {
  Object.assign(answers, lists)
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider>
          <ItemsList
            kind="pull_request"
            workers={Object.keys(lists)}
            sources={sources}
            sourceProblems={[]}
            visible={visible}
            onSelect={onSelect}
          />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
  await settle()
}
const press = async (text: string) => {
  const button = [...host.querySelectorAll('button')].find((one) =>
    one.textContent?.includes(text),
  )
  if (!button) throw new Error(`no button "${text}" in: ${host.textContent}`)
  await act(async () => button.click())
  await settle()
}
const keep = (view: object) =>
  localStorage.setItem(
    'iii-items:1:pull_request:last',
    JSON.stringify({
      source: null,
      query: '',
      sort: 'ready',
      ...view,
    }),
  )
const fail =
  (code: string, message: string, more = {}) =>
  () => {
    throw Object.assign(new Error(message), { code, ...more })
  }

describe('an empty list says why', () => {
  it('nothing is open', async () => {
    await show({ harbor: () => answer() })
    expect(host.textContent).toContain('No open pull requests')
  })

  it('nothing matches, with a way back', async () => {
    keep({ query: 'lamp' })
    await show({
      harbor: ({ search }) => answer({ items: search ? [] : [item('1')] }),
    })
    expect(host.textContent).toContain('Nothing matches “lamp”')
    await press('Show everything')
    // The services are asked once the words stand still.
    await vi.waitFor(async () => {
      await settle()
      expect(host.textContent).toContain('Change 1')
    }, 3_000)
  })

  it('nothing could be read', async () => {
    await show({ harbor: fail('unavailable', 'Harbor does not answer.') })
    expect(host.textContent).toContain('Nothing could be read')
    expect(host.textContent).toContain('Harbor does not answer.')
    expect(host.textContent).not.toContain('No open pull requests')
  })
})

describe('what goes wrong stands above the rows', () => {
  it('shows a good worker’s rows beside one that failed', async () => {
    const until = new Date(Date.now() + 60 * 60_000).toISOString()
    await show(
      {
        harbor: () => answer({ items: [item('1')] }),
        pier: () =>
          answer({
            problems: [
              { code: 'rate_limited', message: 'Too many.', retry_at: until },
            ],
          }),
      },
      [source('harbor', 'Harbor'), source('pier', 'Pier')],
    )
    expect(host.textContent).toContain('Change 1')
    expect(host.textContent).toMatch(/Pier allows no more until .*\d\d/)
  })

  it('keeps the rows when a worker comes back with nothing but a problem', async () => {
    let limited = false
    await show({
      harbor: () =>
        limited
          ? answer({
              problems: [{ code: 'rate_limited', message: 'Too many.' }],
            })
          : answer({ items: [item('1')] }),
    })
    limited = true
    await act(() => queries.invalidateQueries({ queryKey: ['items'] }))
    await settle()
    expect(host.textContent).toContain('Change 1')
    expect(host.querySelector('[role="status"]')).not.toBeNull()
  })

  it('folds more than two, and links to where one signs in', async () => {
    const problem = (place: string) => ({
      code: 'not_found' as const,
      message: `Not found, or this account can’t see it.`,
      place,
    })
    await show(
      {
        harbor: () =>
          answer({ items: [item('1')], problems: ['a/a', 'b/b'].map(problem) }),
      },
      [
        source('harbor', 'Harbor'),
        source('pier', 'Pier', {
          problem: {
            code: 'not_signed_in',
            message: 'Nobody is signed in.',
            sign_in_url: 'https://pier.example.com/login',
          },
        }),
      ],
    )
    expect(host.textContent).toContain('3 problems')
    expect(host.textContent).not.toContain('a/a')
    await press('Show')
    expect(host.textContent).toContain('a/a')
    expect(host.querySelector('a')?.href).toBe('https://pier.example.com/login')
  })

  it('says when a service can’t search', async () => {
    await show({
      harbor: () => answer({ items: [item('1')], unsupported: ['search'] }),
    })
    expect(host.textContent).toContain('Harbor can’t filter by words')
  })
})

describe('load more', () => {
  it('keeps the rows when it fails, and goes on from the same place', async () => {
    let works = false
    await show({
      harbor: ({ cursor }) => {
        if (!cursor) return answer({ items: [item('1')], next: 'two' })
        if (!works) return fail('timeout', 'Harbor took too long.')() as never
        return answer({ items: [item('1'), item('2')] })
      },
    })
    await press('Load more')
    expect(host.textContent).toContain('Change 1')
    expect(host.textContent).toContain('More could not be loaded')
    expect(host.textContent).toContain('Harbor took too long.')
    works = true
    await press('Try again')
    expect(host.querySelectorAll('[data-item-id]')).toHaveLength(2)
    expect(host.textContent).not.toContain('Harbor took too long.')
    expect(calls.map(([, , input]) => (input as ListRequest).cursor)).toEqual([
      undefined,
      'two',
      'two',
    ])
  })
})

it('lets go of a service that is gone', async () => {
  keep({ source: { worker: 'gone', id: 'gone:1' } })
  await show({ harbor: () => answer({ items: [item('1')] }) })
  expect(host.textContent).not.toContain('Change 1')
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label^="Service:"]')?.click(),
  )
  await settle()
  await act(async () =>
    document.querySelector<HTMLElement>('[role=menuitemradio]')?.click(),
  )
  await settle()
  expect(host.textContent).toContain('Change 1')
})

it('asks nothing while nobody sees it', async () => {
  await show({ harbor: () => answer() }, undefined, false)
  expect(calls).toEqual([])
})

it('shows every one of 500 rows and opens the one that is pressed', async () => {
  const items = Array.from({ length: 500 }, (_, index) => item(`${index + 1}`))
  await show({ harbor: () => answer({ items }) })
  const rows = host.querySelectorAll<HTMLElement>('[data-item-id]')
  expect(rows).toHaveLength(500)
  await act(async () => rows[0].click())
  expect(onSelect.mock.calls[0][0]).toMatchObject({ worker: 'harbor' })
})
