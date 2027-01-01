// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act as settle } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { settled } from '../api/settled.fixtures'
import type { ItemAnswer } from '../types'
import { answerWith, HEAD, NEWER, said } from './detail.fixtures'
import { ItemDetail } from './ItemDetail'

const calls = vi.hoisted(() => ({
  callWorker: vi.fn(),
}))
type Told = (event: { items: string[] }) => void
const observed = vi.hoisted(() => [] as { args: object; tell: Told }[])
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (
    _: string,
    { args }: { args: object },
    tell: Told,
  ) => {
    observed.push({ args, tell })
    return () => {}
  },
}))
vi.mock('../api/calls', async (original) => ({
  ...(await original<typeof import('../api/calls')>()),
  ...calls,
}))
vi.mock('./files/FilesTab', () => ({ FilesTab: () => null }))

let root: Root
let queries: QueryClient
let answer: ItemAnswer | Error

const text = () => document.body.textContent ?? ''
const button = (name: string | RegExp) => {
  const found = [...document.querySelectorAll<HTMLElement>('button, a')].find(
    (node) => {
      const label = node.getAttribute('aria-label') ?? node.textContent ?? ''
      return typeof name === 'string' ? label === name : name.test(label)
    },
  )
  if (!found) throw new Error(`No button ${name}`)
  return found
}
const wait = () => settled(queries)
const press = async (name: string | RegExp) => {
  // A busy machine takes longer than one look.
  await vi.waitFor(async () => {
    await wait()
    button(name)
  })
  await settle(async () => button(name).click())
  await wait()
}
const readAgain = async () => {
  await settle(() => queries.invalidateQueries({ queryKey: ['items', 'item'] }))
  await wait()
}

async function open(first: ItemAnswer) {
  answer = first
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id={first.item.id}
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await wait()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  calls.callWorker.mockReset().mockImplementation(async (_, name: string) => {
    if (name === 'sources') return { sources: [] }
    if (answer instanceof Error) throw answer
    return answer
  })
  queries = new QueryClient()
  const host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await settle(async () => root.unmount())
  queries.clear()
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('keeps the commit on the screen until the newer one is loaded', async () => {
  await open(answerWith())
  answer = answerWith(
    { talk: [said('later')] },
    { branch: { head: 'winter', base: 'main', head_sha: NEWER } },
  )
  await readAgain()
  expect(text()).toContain(`This is still ${HEAD.slice(0, 7)}`)
  expect(text()).toContain('Words of later')
  await press('Load new commits')
  expect(text()).not.toContain('New commits were pushed')
})

it('keeps what is there when a refresh fails, and says so', async () => {
  await open(answerWith({ talk: [said('one')] }))
  answer = Object.assign(new Error('Harbor does not answer.'), {
    code: 'unavailable',
  })
  await readAgain()
  expect(text()).toContain('Words of one')
  expect(text()).toContain('Harbor does not answer. This is from')
})

it('shows a check in a state it doesn’t know, and doesn’t call it passed', async () => {
  const odd = { id: '3', name: 'tide', state: 'cancelled' as 'failed' }
  await open(answerWith({ checks: [odd] }))
  expect(button('Checks: 1 waiting of 1')).toBeTruthy()
  await press(/^Checks: /)
  expect(text()).toContain('Cancelled')
})

it('shows the milestone once, though it is among the fields as well', async () => {
  const fields = [
    { name: 'milestone', value: 'Winter' },
    { name: 'due', value: 'Friday' },
  ]
  const milestone = { id: '1', title: 'Winter' }
  await open(answerWith({ milestone }, { fields }))
  expect(text().split('Winter')).toHaveLength(2)
  expect(text()).toContain('Milestone')
  expect(text()).not.toContain('milestone')
  expect(text()).toContain('Friday')
  // Only among the fields: there it stays.
  answer = answerWith({}, { fields })
  await readAgain()
  expect(text()).not.toContain('Milestone')
  expect(text()).toContain('milestone')
  expect(text()).toContain('Winter')
})

it('holds back pictures from elsewhere, and leads relative links there', async () => {
  const value =
    '[plan](docs/plan.md) ![quay](https://pics.example/quay.png) <img src="https://pics.example/two.png">'
  const base_url = 'https://code.example/harbor/ferry/blob/main/'
  await open(answerWith({ body: { markup: 'markdown', value, base_url } }))
  expect(document.querySelector('img')).toBeNull()
  expect(text().match(/from pics\.example/g)).toHaveLength(2)
  expect(document.querySelector('a[href$="docs/plan.md"]')).toHaveProperty(
    'href',
    `${base_url}docs/plan.md`,
  )
})

it('finds files somebody uploaded, where the service keeps them apart', async () => {
  const link = (name: string) =>
    document.querySelector<HTMLAnchorElement>(`a[href$="${name}"]`)?.href
  const value =
    '[log](/uploads/ab12/log.txt) [plan](/docs/plan.md) [far](//far.example/x.md)'
  const base_url = 'https://code.example/harbor/ferry/-/blob/main/'
  const uploads_url = 'https://code.example/harbor/ferry'
  const body = { markup: 'markdown', value, base_url }
  await open(answerWith({ body: { ...body, uploads_url } }))
  expect(link('log.txt')).toBe(`${uploads_url}/uploads/ab12/log.txt`)
  expect(link('plan.md')).toBe(`${base_url}docs/plan.md`)
  expect(link('x.md')).toBe('https://far.example/x.md')
})

it('starts from the host where nothing is said of uploads', async () => {
  const base_url = 'https://code.example/harbor/ferry/blob/main/'
  const value = '[plan](/docs/plan.md)'
  await open(answerWith({ body: { markup: 'markdown', value, base_url } }))
  expect(document.querySelector('a[href$="docs/plan.md"]')).toHaveProperty(
    'href',
    'https://code.example/docs/plan.md',
  )
})

it('hears of a change where the item is now, whatever it was opened as', async () => {
  observed.length = 0
  answer = answerWith()
  const { id, host, scope } = answer.item
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id="pull_request:code.example/old/name#12"
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await wait()
  expect(observed.at(-1)?.args).toEqual({
    kinds: ['pull_request'],
    places: [{ host, scope }],
  })
  answer = answerWith({}, { title: 'Read the summer plan' })
  await settle(async () => observed.at(-1)?.tell({ items: [id] }))
  await vi.waitFor(async () => {
    await wait()
    expect(text()).toContain('Read the summer plan')
  })
})

it('opens an issue as an issue, whatever it was asked as', async () => {
  await open(answerWith({}, { kind: 'issue', branch: null }))
  expect(document.querySelector('[role=tablist]')).toBeNull()
  expect(text()).toContain('Nothing has happened here yet.')
})
