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

const observed = vi.hoisted(() => [] as [string, object][])
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (name: string, { args }: { args: object }) => {
    observed.push([name, args])
    return () => {}
  },
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => ({ views: [] }) }),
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
  observed.length = 0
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
  readsSources = false,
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
            readsSources={readsSources}
            visible={visible}
            selected={null}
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
const row = (text: string) =>
  [...document.querySelectorAll<HTMLElement>('[role^=menuitem]')].find((one) =>
    one.textContent?.includes(text),
  )
const keep = (view: object) =>
  localStorage.setItem(
    'iii-items:1:pull_request:last',
    JSON.stringify({
      mine: 'any',
      state: 'open',
      source: null,
      places: [],
      filters: {},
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
    keep({ filters: { author: 'bo' }, query: 'lamp' })
    await show({
      harbor: ({ filters }) =>
        answer({ items: filters?.author ? [] : [item('1')] }),
    })
    expect(host.textContent).toContain('Nothing matches “lamp”')
    await press('Clear search and filters')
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

  it('names the filters a service can’t apply', async () => {
    // One worker for both: the rows it gives are those of the other one.
    await show(
      {
        harbor: () => answer({ items: [item('1')], unsupported: ['checks'] }),
      },
      [
        source('harbor', 'Harbor'),
        source('harbor', 'Pier', { id: '2', filters: ['checks'] }),
      ],
    )
    expect(host.textContent).toContain('Harbor can’t filter by checks')
    expect(host.textContent).toContain('Change 1')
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

describe('the filter menu', () => {
  it('keeps what a service can’t do, grey and with the reason', async () => {
    await show({ harbor: () => answer({ items: [item('1')] }) })
    await press('Filters')
    expect(row('Checks')?.textContent).toContain('Harbor can’t do this')
    expect(row('Checks')?.getAttribute('aria-disabled')).toBe('true')
    expect(row('Draft')?.getAttribute('aria-disabled')).not.toBe('true')
  })

  it('says for whom a filter doesn’t count', async () => {
    const list = () => answer({ items: [item('1')] })
    await show({ harbor: list, pier: list }, [
      source('harbor', 'Harbor'),
      source('pier', 'Pier', { filters: ['author'] }),
    ])
    await press('Filters')
    expect(row('Draft')?.textContent).toContain('Not on Pier')
  })

  it('offers the names of the rows when the worker has no list of them', async () => {
    await show(
      {
        harbor: () =>
          answer({ items: [item('1', { author: { id: 'bo', name: 'Bo' } })] }),
      },
      [source('harbor', 'Harbor', { host: 'git.example.com' })],
    )
    await press('Filters')
    await act(async () => row('Author')?.click())
    await settle()
    expect(document.body.textContent).toContain('From the rows loaded')
    await act(async () => row('Bo')?.click())
    await settle()
    const lists = calls.filter(([, name]) => name === 'list')
    expect(lists[lists.length - 1][2]).toMatchObject({
      filters: { author: 'bo' },
    })
  })
})

it('opens the row a pasted address means, and searches nothing', async () => {
  await show({ harbor: () => answer({ items: [item('48')] }) })
  const paste = new Event('paste', { bubbles: true, cancelable: true })
  Object.assign(paste, {
    clipboardData: {
      getData: () => 'https://git.example.com/quay/tide/pull/48/files',
    },
  })
  await act(async () => host.querySelector('input')?.dispatchEvent(paste))
  expect(onSelect.mock.calls[0][0].row.key).toBe('48')
  expect(paste.defaultPrevented).toBe(true)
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

it('asks for a filter of the service by itself, until something else is set', async () => {
  keep({
    state: 'all',
    source: { worker: 'harbor', id: 'harbor:1' },
    theirs: { id: '10', name: 'Late ones' },
  })
  const lists = {
    harbor: () => answer({ items: [item('1')] }),
    pier: () => answer(),
  }
  await show(lists, [source('harbor', 'Harbor'), source('pier', 'Pier')])
  const asked = () => calls.at(-1) as [string, string, ListRequest]
  expect(new Set(calls.map(([worker]) => worker))).toEqual(new Set(['harbor']))
  expect(asked()[2]).toMatchObject({ sources: ['harbor:1'], view: '10' })
  for (const other of ['mine', 'state', 'places', 'filters', 'search'])
    expect(asked()[2]).not.toHaveProperty(other)

  const search = host.querySelector('input') as HTMLInputElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(search, 'tide')
    search.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await act(() => new Promise((done) => setTimeout(done, 300)))
  expect(asked()[2]).toMatchObject({ state: 'open', search: 'tide' })
  expect(asked()[2]).not.toHaveProperty('view')
})

it('asks for places before it shows everyone’s', async () => {
  keep({ mine: 'all' })
  await show({ harbor: () => answer({ items: [item('1')] }) }, [
    source('harbor', 'Harbor', { host: 'git.example.com' }),
  ])
  await act(async () =>
    (host.querySelector('[role=checkbox]') as HTMLElement).click(),
  )
  await press('Show')
  const last = calls[calls.length - 1][2] as ListRequest
  expect(last.places).toEqual(['git.example.com/quay/tide'])
  expect(last.mine).toBeUndefined()
})

it('asks for the choices of more than ten places in parts, and shows one twice typed once', async () => {
  const places = Array.from({ length: 11 }, (_, n) => ({
    host: 'harbor.example.com',
    scope: `quay/${n}`,
  }))
  keep({ places, query: 'label:bug label:BUG' })
  await show({ harbor: () => answer({ items: [item('1')] }) })
  await press('Filters')
  expect(row('Labels')?.textContent).not.toContain('chosen')
  await act(async () => row('Labels')?.click())
  await settle()
  const asked = calls.filter(([, name]) => name === 'choices')
  expect(
    asked.map(([, , input]) => (input as ListRequest).places?.length),
  ).toEqual([10, 1])
})

it('offers only the people of the places that are chosen', async () => {
  const by = (host: string, name: string) =>
    answer({
      items: [
        item('1', { id: host, host, author: { id: name.toLowerCase(), name } }),
      ],
    })
  await show(
    {
      harbor: () => by('harbor.example.com', 'Bo'),
      pier: () => by('pier.example.com', 'Ida'),
    },
    [source('harbor', 'Harbor'), source('pier', 'Pier')],
  )
  await press('Filters')
  await act(async () => row('Place')?.click())
  await act(async () => row('pier.example.com')?.click())
  await settle()
  await act(async () => row('Author')?.click())
  await settle()
  expect(row('Ida')).toBeTruthy()
  expect(row('Bo')).toBeUndefined()
})

it('offers no people of a chosen place whose service is left out', async () => {
  const by = (host: string, name: string) =>
    answer({
      items: [item('1', { id: host, host, author: { id: '1', name } })],
    })
  keep({
    places: ['harbor.example.com', 'pier.example.com'].map((host) => ({
      host,
      scope: 'quay/tide',
    })),
  })
  await show(
    {
      harbor: () => by('harbor.example.com', 'Bo'),
      pier: () => by('pier.example.com', 'Ida'),
    },
    [source('harbor', 'Harbor'), source('pier', 'Pier')],
  )
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label^="Service:"]')?.click(),
  )
  await settle()
  await act(async () => row('Harbor')?.click())
  await settle()
  await press('Filters')
  await act(async () => row('Author')?.click())
  await settle()
  expect(row('Bo')).toBeTruthy()
  expect(row('Ida')).toBeUndefined()
})

it('clears what was typed as a filter, and keeps the words', async () => {
  keep({ query: 'author:bo tide' })
  await show({ harbor: () => answer({ items: [item('1')] }) })
  await press('Filters')
  await act(async () => row('Clear filters')?.click())
  await settle()
  expect(host.querySelector('input')?.value).toBe('tide')
})

it('asks only the service a chosen place is on', async () => {
  keep({ places: [{ host: 'pier.example.com', scope: 'quay/tide' }] })
  await show(
    { harbor: () => answer(), pier: () => answer({ items: [item('1')] }) },
    [source('harbor', 'Harbor'), source('pier', 'Pier')],
  )
  const lists = calls.filter(([, called]) => called === 'list')
  expect(new Set(lists.map(([worker]) => worker))).toEqual(new Set(['pier']))
  // What it hears of is what it shows, not only what concerns the person.
  const places = [{ host: 'pier.example.com', scope: 'quay/tide' }]
  expect(observed).toEqual([
    ['pier::items::on-change', { kinds: ['pull_request'], places }],
  ])
  expect(host.textContent).toContain('Change 1')
})

it('doesn’t wait for a place nobody is signed in at', async () => {
  keep({ places: [{ host: 'gone.example.com', scope: 'quay/tide' }] })
  await show({ harbor: () => answer({ items: [item('1')] }) })
  expect(calls).toEqual([])
  expect(host.textContent).toContain(
    'Not looked at: quay/tide (gone.example.com)',
  )
  expect(host.textContent).not.toContain('Nothing matches')
})

it('says nothing is there only once every account is known', async () => {
  keep({ places: [{ host: 'harbor.example.com', scope: 'quay/tide' }] })
  await show({ harbor: () => answer() }, undefined, true, true)
  expect(host.textContent).not.toContain('Nothing matches')
  expect(host.textContent).toContain('Loading pull requests')
  await show({ harbor: () => answer() })
  expect(host.textContent).toContain('Nothing matches')
})

it('shows every one of 500 rows and opens the one that is pressed', async () => {
  const items = Array.from({ length: 500 }, (_, index) => item(`${index + 1}`))
  await show({ harbor: () => answer({ items }) })
  const rows = host.querySelectorAll<HTMLElement>('[data-item-id]')
  expect(rows).toHaveLength(500)
  await act(async () => rows[0].click())
  expect(onSelect.mock.calls[0][0]).toMatchObject({ worker: 'harbor' })
})

it('shows the branch, and the repository unless only one was chosen', async () => {
  const branch = { head: 'fix/high-water', base: 'main', head_sha: 'a' }
  const lists = { harbor: () => answer({ items: [item('1', { branch })] }) }
  const words = () => host.querySelector('[data-item-id]')?.textContent
  await show(lists)
  expect(words()).toContain('fix/high-water')
  expect(words()).toContain('quay/tide')
  act(() => root.unmount())
  root = createRoot(host)
  keep({ places: [{ host: 'harbor.example.com', scope: 'quay/tide' }] })
  await show(lists)
  expect(words()).toContain('fix/high-water')
  expect(words()).not.toContain('quay/tide')
})
