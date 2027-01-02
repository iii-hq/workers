// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Click } from '../api/clicks'
import { settled } from '../api/settled.fixtures'
import { YouChanged } from './YouChanged'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const NOW = Date.parse('2027-01-02T12:00:00Z')
const answers = vi.hoisted(() => ({}) as Record<string, object | Error>)
const answerOf = (name: string) => {
  const answer = answers[name]
  if (answer instanceof Error) throw answer
  return answer
}
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (name: string) =>
      name === 'engine::functions::list'
        ? {
            functions: [
              ...Object.keys(answers),
              'else::items::clicks::more',
            ].map((function_id) => ({ function_id })),
          }
        : answerOf(name),
  }),
}))

const click = (more: Partial<Click> = {}): Click => ({
  at: '2027-01-02T11:55:00Z',
  became: 'done',
  do: 'mr_comment',
  id: 'pull_request:gitlab.com/ada/engine#12',
  label: '!12',
  scope: 'ada/engine',
  ...more,
})

let root: Root
let host: HTMLElement
let queries: QueryClient
const onSelect = vi.fn()
beforeEach(() => {
  for (const name of Object.keys(answers)) delete answers[name]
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
const show = async (kind: 'pull_request' | 'issue' = 'pull_request') => {
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <YouChanged kind={kind} visible now={NOW} onSelect={onSelect} />
      </QueryClientProvider>,
    ),
  )
  await settled(queries)
}
const text = () => host.textContent ?? ''
const press = async (words: string) => {
  const button = [...host.querySelectorAll('button')].find((one) =>
    one.textContent?.includes(words),
  )
  if (!button) throw new Error(`No button ${words} in ${text()}`)
  await act(async () => button.click())
}

it('shows nothing where no worker writes clicks down, or nobody clicked', async () => {
  await show()
  expect(text()).toBe('')
  answers['gitlab::items::clicks'] = { clicks: [] }
  await act(() => queries.invalidateQueries())
  await settled(queries)
  expect(text()).toBe('')
})

it('says the newest in one line, and all of them on a click, each of which opens its item', async () => {
  answers['gitlab::items::clicks'] = {
    clicks: [
      click({ do: 'mr_labels', became: 'failed' }),
      click({
        at: '2027-01-02T09:00:00Z',
        do: 'issue_comment',
        id: 'issue:gitlab.com/ada/engine#3',
        label: '#3',
      }),
      click({ at: '2027-01-01T09:00:00Z', do: 'something_new' }),
    ],
  }
  answers['github::items::clicks'] = {
    clicks: [click({ at: '2027-01-02T11:59:00Z', label: '#7' })],
  }
  await show()
  expect(text()).toContain('You changed: Comment · #7 in ada/engine, 1m ago')
  expect(text()).not.toContain('Labels')
  await press('All 3')
  expect(text()).toContain('Labels · !12 in ada/engine (may not have worked)')
  expect(text()).toContain('something new · !12')
  // That one is on the page of issues.
  expect(text()).not.toContain('#3')
  await press('Labels')
  expect(onSelect).toHaveBeenCalledWith({
    worker: 'gitlab',
    id: 'pull_request:gitlab.com/ada/engine#12',
  })
  await show('issue')
  expect(text()).toContain('Comment · #3')
})

it('says when a worker holds changes back after too many', async () => {
  answers['gitlab::items::clicks'] = {
    clicks: [click()],
    held_until: '2027-01-02T12:40:00Z',
  }
  await show()
  expect(text()).toContain('gitlab makes none without your approval')
})

it('names a worker that doesn’t answer, and hides nothing of the others', async () => {
  answers['gitlab::items::clicks'] = {
    clicks: [click()],
    held_until: '2027-01-02T12:40:00Z',
  }
  answers['jira::items::clicks'] = new Error('It is away.')
  await show()
  expect(text()).toContain('You changed: Comment · !12')
  expect(text()).toContain('gitlab makes none without your approval')
  expect(text()).toContain(
    'What was changed through jira can’t be read just now.',
  )
})
