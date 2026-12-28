// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { settled } from './api/settled.fixtures'
import { act as action, answerWith, said } from './detail/detail.fixtures'
import ItemsPage from './index'
import type { ItemAnswer } from './types'

const OLD = 'issue:code.example/old#3'
const issue = { kind: 'issue' as const, ref: '10' }
const can = [
  action('comment', {
    needs: [{ field: 'body', name: 'Comment', required: true }],
  }),
]
const before = answerWith({ can }, { ...issue, id: OLD, label: 'OLD-3' })
const moved = answerWith(
  { can, read_at: '2027-01-01T00:00:00Z' },
  { ...issue, id: 'issue:code.example/new#7', label: 'NEW-7' },
)

const server = vi.hoisted(() => ({
  answer: undefined as unknown,
  runAction: vi.fn(),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => ({ views: [] }),
    addConnectionStateListener: () => () => {},
  }),
}))
vi.mock('@/hooks/use-workers-changed', () => ({ useWorkersChanged: () => {} }))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async () => () => {},
}))
vi.mock('./api/calls', async (original) => ({
  ...(await original<typeof import('./api/calls')>()),
  findItemWorkers: async () => ['made-up'],
  runAction: server.runAction,
  callWorker: async (_: string, name: string) =>
    name === 'list'
      ? {
          // Read before the move: it still has the old name.
          items: [before.item],
          problems: [],
          read_at: before.read_at,
          refresh_after_ms: 60_000,
        }
      : name === 'read'
        ? server.answer
        : {
            sources: [
              {
                id: 'made-up:1',
                provider: 'made-up',
                name: 'Harbor',
                host: 'code.example',
                me: 'mira',
                kinds: ['issue'],
                states: ['open'],
                filters: [],
                sorts: ['updated'],
              },
            ],
          },
}))

let root: Root
let queries: QueryClient
const settle = () => settled(queries)
const find = <Node extends HTMLElement>(selector: string) =>
  document.querySelector<Node>(selector)
const row = () => find(`[data-item-id="${OLD}"]`)
const box = () => find<HTMLTextAreaElement>('[data-item-pane] textarea')
const press = async (name: string) => {
  const all = [
    ...document.querySelectorAll<HTMLElement>('button, [role^=menuitem]'),
  ]
  const found = all
    .filter(
      (one) => (one.getAttribute('aria-label') ?? one.textContent) === name,
    )
    .at(-1)
  if (!found) throw new Error(`No button ${name}`)
  await act(async () => found.click())
  await settle()
}
const read = async (answer: ItemAnswer) => {
  server.answer = answer
  await act(() => queries.invalidateQueries({ queryKey: ['items', 'item'] }))
  await settle()
}
const label = () => find('[data-item-pane]')?.getAttribute('aria-label')
const write = (text: string) =>
  act(async () => {
    const field = box() as HTMLTextAreaElement
    field.focus()
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      'value',
    )?.set?.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  server.answer = before
  server.runAction.mockReset().mockResolvedValue({})
  queries = new QueryClient()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemsPage
          kind="issue"
          visible
          paneId="one"
          onRequestClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await settle()
  await act(async () => row()?.click())
  await settle()
})
afterEach(async () => {
  await act(async () => root.unmount())
  queries.clear()
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('follows an issue that was moved, and goes back to its row', async () => {
  await read(moved)
  expect(label()).toContain('NEW-7')
  expect(row()?.getAttribute('aria-current')).toBe('true')
  await press('Close')
  expect(find('[data-item-pane]')).toBeNull()
  expect(document.activeElement).toBe(row())
})

it('takes nothing away on a move that somebody is at', async () => {
  await write('Half a tho')
  const field = box()
  await read(moved)
  expect(label()).toContain('NEW-7')
  expect(box()).toBe(field)
  expect(document.activeElement).toBe(field)
  expect(field?.value).toBe('Half a tho')
})

it('says under the new name what became of a write', async () => {
  let fail = (_: unknown) => {}
  server.runAction.mockReturnValue(
    new Promise((_, reject) => {
      fail = reject
    }),
  )
  await write('Looks right')
  await press('Comment')
  await read(moved)
  await act(async () => fail({ code: 'timeout', message: 'No answer.' }))
  await settle()
  expect(label()).toContain('NEW-7')
  expect(document.body.textContent).toContain('may have been done')
  expect(box()?.value).toBe('Looks right')
  // It arrived after all: the box is emptied, so it can't go out twice.
  const body = { markup: 'markdown' as const, value: 'Looks right' }
  await read({
    ...moved,
    read_at: '2027-01-01T00:01:00Z',
    talk: [said('mine', { body, at: '2027-01-01T00:00:30Z' })],
  })
  expect(box()?.value).toBe('')
})
