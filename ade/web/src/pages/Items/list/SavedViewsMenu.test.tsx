// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import type { WorkerSource } from '../api/queries'

import { settled } from '../api/settled.fixtures'

import { SavedViewsMenu } from './SavedViewsMenu'
import {
  changedTo,
  defaultView,
  filterCount,
  isNarrowed,
  isTold,
  ownView,
  type View,
  viewOfTheirs,
} from './view'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

interface Kept {
  kind: string
  id: string
  name: string
  view: object
}
const server = vi.hoisted(() => ({
  views: [] as Kept[],
  down: false,
  wait: undefined as Promise<void> | undefined,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (fn: string, input: Kept) => {
      const name = fn.replace('ade::saved-views::', '')
      if (name === 'list')
        return { views: server.views.filter(({ kind }) => kind === input.kind) }
      await server.wait
      if (server.down) throw new Error('the saved views can’t be written')
      if (name === 'change') {
        const there = server.views.find(({ id }) => id === input.id)
        if (!there) throw new Error('this view is no longer there')
        Object.assign(there, input)
        return { ok: true }
      }
      const others = server.views.filter(({ id }) => id !== input.id)
      server.views = name === 'save' ? [...others, input] : others
      return { ok: true }
    },
  }),
}))

let root: Root
let queries: QueryClient
const onApply = vi.fn()
const settle = () => settled(queries)
const shown = () => document.body.textContent ?? ''

beforeEach(() => {
  server.views = []
  server.down = false
  server.wait = undefined
  onApply.mockClear()
  queries = new QueryClient()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
})

async function show(view: View, sources: readonly WorkerSource[] = []) {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <SavedViewsMenu
          kind="issue"
          view={view}
          sources={sources}
          onApply={onApply}
        />
      </QueryClientProvider>,
    ),
  )
  await settle()
}
async function openMenu() {
  const button = document.querySelector<HTMLElement>(
    'button[aria-label^="Saved views"]',
  )
  await act(async () => button?.click())
  await settle()
}
async function pick(words: string) {
  const entry = [
    ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
  ].find((one) => one.textContent?.includes(words))
  if (!entry) throw new Error(`no entry "${words}" in: ${shown()}`)
  await act(async () => entry.click())
  await settle()
}

it('has the views of the server, also one from an older console', async () => {
  server.views = [
    { kind: 'issue', id: 'a', name: 'Bugs', view: { query: 'label:bug' } },
    { kind: 'pull_request', id: 'b', name: 'Not here', view: {} },
  ]
  await show(defaultView('issue'))
  await openMenu()
  expect(shown()).not.toContain('Not here')
  await pick('Bugs')
  expect(onApply).toHaveBeenCalledWith({
    ...defaultView('issue'),
    query: 'label:bug',
  })
})

it('changes the filters alone, and keeps the name another window gave', async () => {
  const usual = defaultView('issue')
  server.views = [{ kind: 'issue', id: 'a', name: 'Bugs', view: usual }]
  await show(usual)
  await openMenu()
  await pick('Bugs')
  await show({ ...usual, query: 'label:bug' })
  server.views[0].name = 'All bugs'
  await openMenu()
  await pick('Update')
  expect(server.views).toMatchObject([
    { name: 'All bugs', view: { query: 'label:bug' } },
  ])
})

it('takes what it can use of a view with another form', async () => {
  const filters = { labels: null, not_labels: ['later', 3], draft: 'no' }
  const view = { places: null, query: 'login', sort: 'by_luck', filters }
  server.views = [{ kind: 'issue', id: 'a', name: 'Odd', view }]
  await show(defaultView('issue'))
  await openMenu()
  await pick('Odd')
  expect(onApply).toHaveBeenCalledWith({
    ...defaultView('issue'),
    query: 'login',
    filters: { not_labels: ['later'] },
  })
})

it('says it when a view could not be deleted, and keeps it', async () => {
  const view = defaultView('issue')
  server.views = [{ kind: 'issue', id: 'a', name: 'Usual', view }]
  await show(view)
  await openMenu()
  server.down = true
  await pick('Delete')
  expect(shown()).toContain('can’t be written')
  server.down = false
  await pick('Delete')
  expect(server.views).toEqual([])
  await openMenu()
  expect(shown()).not.toContain('Usual')
})

it('lists the filters somebody saved at the service, each on its own site', async () => {
  const jira: WorkerSource = {
    worker: 'jira',
    id: 'j1',
    provider: 'jira',
    name: 'Jira',
    host: 'acme.example.net',
    kinds: ['issue'],
    states: [],
    filters: [],
    sorts: [],
    views: [{ id: '10', name: 'Late ones' }],
  }
  const usual = defaultView('issue')
  await show({ ...usual, sort: 'oldest' }, [jira])
  await openMenu()
  expect(shown()).toContain('Saved in Jira')
  await pick('Late ones')
  expect(onApply).toHaveBeenLastCalledWith({
    ...usual,
    sort: 'oldest',
    // It says itself which ones: closed ones can be among them.
    state: 'all',
    source: { worker: 'jira', id: 'j1' },
    theirs: { id: '10', name: 'Late ones' },
  })
  await show(onApply.mock.lastCall?.[0], [jira])
  expect(
    document.querySelector('[aria-label="Saved views: Late ones"]'),
  ).toBeTruthy()
})

it('keeps a filter with the same number on another site apart', () => {
  const one = { worker: 'jira', id: 'j1' } as WorkerSource
  const theirs = { id: '10', name: 'Late ones' }
  const usual = defaultView('issue')
  const first = viewOfTheirs('issue', one, theirs, usual)
  const other = viewOfTheirs('issue', { ...one, id: 'j2' }, theirs, first)
  expect(changedTo(first, other)).toBe(other)
  // Nothing is set in the menu of filters, but it can be taken back.
  expect(filterCount(first)).toBe(0)
  // Its worker doesn't know what it is about, so it can change unheard.
  const nothing = { text: '', filters: {}, dropped: [] }
  expect(isTold(first, nothing)).toBe(false)
  expect(isTold(usual, nothing)).toBe(true)
  expect(isTold({ ...usual, state: 'closed' }, nothing)).toBe(true)
  expect(isNarrowed(first)).toBe(true)
  // What is as usual can be chosen too, and gives the filter up.
  expect(changedTo(first, { ...ownView(first), mine: 'any' })).toMatchObject({
    mine: 'any',
    theirs: null,
    state: 'open',
  })
  expect(changedTo(first, { ...first, sort: 'oldest' }).theirs).toEqual(theirs)
  expect(
    changedTo(first, { ...first, places: [{ host: 'a', scope: 'B' }] }),
  ).toMatchObject({ theirs: null, state: 'open' })
})

it('doesn’t close the name somebody types when an earlier save ends', async () => {
  let end = () => {}
  server.wait = new Promise((resolve) => {
    end = resolve
  })
  await show(defaultView('issue'))
  const field = () => document.querySelector<HTMLInputElement>('input')
  const type = (text: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set?.call(field(), text)
      field()?.dispatchEvent(new Event('input', { bubbles: true }))
    })
  const press = (name: string) =>
    act(async () =>
      [...document.querySelectorAll('button')]
        .find(({ textContent }) => textContent === name)
        ?.click(),
    )
  const openEditor = async () => {
    await act(async () =>
      document
        .querySelector<HTMLElement>('button[aria-label^="Saved views"]')
        ?.click(),
    )
    await act(async () =>
      [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')]
        .find(({ textContent }) => textContent?.includes('Save this view'))
        ?.click(),
    )
  }
  await openEditor()
  await type('First')
  await press('Save')
  await press('Cancel')
  await openEditor()
  await type('Second')
  end()
  await settle()
  expect(server.views).toMatchObject([{ name: 'First' }])
  expect(field()?.value).toBe('Second')
})
