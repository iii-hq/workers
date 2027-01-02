// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act as settle } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { settled } from '../api/settled.fixtures'
import type { Check, ItemAnswer } from '../types'
import { act, answerWith } from './detail.fixtures'
import { ItemDetail } from './ItemDetail'

const calls = vi.hoisted(() => ({
  callWorker: vi.fn(),
  runAction: vi.fn(),
}))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async () => () => {},
}))
vi.mock('../api/calls', async (original) => ({
  ...(await original<typeof import('../api/calls')>()),
  ...calls,
}))
vi.mock('./files/FilesTab', () => ({ FilesTab: () => null }))

const LOG = act('log', { input: { run_id: 7, job_id: 71 } })
const AGAIN = act('rerun_check', { input: { job_id: 71 }, asks: true })
const build = (more: Partial<Check> = {}): Check => ({
  id: '71',
  name: 'build',
  group: 'CI',
  state: 'failed',
  url: 'https://code.example/runs/71',
  can: [LOG, AGAIN],
  ...more,
})
const steps = [
  {
    job: 'build',
    step: 'Run tests',
    errors: ['expected 3, got <b>2</b>'],
    lines: ['one passed', 'expected 3, got <b>2</b>'],
    left_out: 1200,
  },
]

let root: Root
let queries: QueryClient
let answer: ItemAnswer

const wait = () => settled(queries)
const dialog = () => document.querySelector('[role=dialog]')
const button = (name: string, within: ParentNode = document) =>
  [...within.querySelectorAll<HTMLElement>('button, a')].find(
    (node) =>
      (node.getAttribute('aria-label') ?? node.textContent ?? '') === name,
  )
const press = async (name: string, within?: ParentNode) => {
  const found = button(name, within)
  if (!found) throw new Error(`No button ${name}`)
  await settle(async () => found.click())
  await wait()
}
const show = async (checks: Check[], unread: string[] = []) => {
  answer = answerWith({ checks, unread })
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id={answer.item.id}
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await settle(() => queries.invalidateQueries({ queryKey: ['items', 'item'] }))
  await wait()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  calls.runAction
    .mockReset()
    .mockImplementation(async ({ action }) =>
      action === 'log' ? { steps } : {},
    )
  calls.callWorker
    .mockReset()
    .mockImplementation(async (_, name: string) =>
      name === 'sources' ? { sources: [] } : answer,
    )
  queries = new QueryClient()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await settle(async () => root.unmount())
  queries.clear()
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('shows the end of a failed check’s log, as text', async () => {
  await show([build()])
  // What failed is there without unfolding anything, and nothing is read yet.
  expect(calls.runAction).not.toHaveBeenCalled()
  await press('Log of CI / build')
  expect(calls.runAction.mock.calls).toEqual([[LOG]])
  const said = dialog()?.textContent
  for (const part of [
    'CI / build',
    'build / Run tests',
    '1200 lines before this aren’t shown.',
    'one passed',
    'expected 3, got <b>2</b>',
  ])
    expect(said).toContain(part)
  expect(dialog()?.querySelector('pre b')).toBeNull()
  expect(dialog()?.querySelector('pre .text-alert')?.textContent).toContain(
    'got',
  )
})

it('runs one check again only after a yes that names it', async () => {
  await show([build()])
  await press('Log of CI / build')
  await press('Run CI / build again', dialog() ?? undefined)
  expect(calls.runAction).toHaveBeenCalledTimes(1)
  expect(document.querySelectorAll('[role=dialog]')).toHaveLength(1)
  expect(dialog()?.textContent).toContain('Run this check again: #12?')
  expect(
    dialog()
      ?.querySelector('[data-agent-confirm]')
      ?.getAttribute('data-agent-confirm'),
  ).toBe('Run the check CI / build of #12 in harbor/ferry')
  await press('Run this check again', dialog() ?? undefined)
  expect(calls.runAction).toHaveBeenLastCalledWith(AGAIN, {})
  expect(document.body.textContent).toContain('The check runs again.')
})

it('follows the check while its log is open', async () => {
  await show([build()])
  await press('Log of CI / build')
  // After another run it is another check, with no log yet.
  await show([build({ id: '72', state: 'running', can: null })])
  expect(dialog()?.textContent).toContain('It is running.')
  expect(dialog()?.textContent).not.toContain('one passed')
  await show([])
  expect(dialog()?.textContent).toContain('The newest run has no such check.')
})

it('never takes another check of the same name for it', async () => {
  const twin = build({ id: '80' })
  await show([build(), twin])
  await press('Log of CI / build')
  await show([build({ id: '75', state: 'running', can: null }), twin])
  expect(dialog()?.textContent).toContain('The newest run has no such check.')
  expect(button('Run CI / build again', dialog() ?? undefined)).toBeUndefined()
})

it('keeps the log and the list when the checks can’t be read, or run again', async () => {
  await show([build()])
  await press('Log of CI / build')
  await show([], ['checks'])
  expect(dialog()?.textContent).toContain('one passed')
  await press('Close', dialog() ?? undefined)
  await show([build({ id: '72', state: 'running', can: null })])
  // The list was open by itself, and stays.
  expect(button('Details of CI / build')).toBeDefined()
})

it('says why there is no log', async () => {
  calls.runAction.mockResolvedValueOnce({ steps: [] })
  await show([build()])
  await press('Log of CI / build')
  expect(dialog()?.textContent).toContain('There is no log yet')
  calls.runAction.mockRejectedValueOnce(new Error('No way to the service'))
  await press('Refresh', dialog() ?? undefined)
  expect(dialog()?.textContent).toContain('No way to the service')
  await press('Refresh', dialog() ?? undefined)
  expect(dialog()?.textContent).toContain('one passed')
})

it('keeps only the link where the service offers nothing', async () => {
  const why = 'Other jobs of this run are not done yet.'
  await show([
    build({ can: null }),
    build({
      id: '8',
      name: 'lint',
      can: [act('rerun_check', { asks: true, blocked: { why } })],
    }),
  ])
  expect(button('Log of CI / build')).toBeUndefined()
  expect(button('Run CI / build again')).toBeUndefined()
  expect(button('Details of CI / build')?.getAttribute('href')).toBe(
    'https://code.example/runs/71',
  )
  await press('Run CI / lint again')
  expect(dialog()).toBeNull()
})
