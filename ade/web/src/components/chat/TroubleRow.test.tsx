// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createModelTroubles } from '@/lib/model-trouble'
import type { Message, SystemMessage } from '@/types/chat'
import { SystemNotice } from './SystemNotice'

let host: HTMLDivElement
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const at = (minute: number) => new Date(2026, 0, 5, 13, minute).getTime()
const failure = (
  minute: number,
  code: string,
  detail: string,
): SystemMessage => ({
  id: `f${minute}`,
  role: 'system',
  kind: 'turn-failure',
  content: 'It failed.',
  technicalDetails: { code, detail, provider: 'openai' },
  createdAt: at(minute),
})
const answer: Message = {
  id: 'a',
  role: 'assistant',
  content: 'Done',
  createdAt: at(9),
}

async function show(messages: Message[], working = false) {
  const [row] = createModelTroubles()(messages, { working, carriesOnAt: null })
  await act(async () =>
    root.render(<SystemNotice message={row as SystemMessage} />),
  )
  return host.querySelector('article') as HTMLElement
}
const DOWN = 'router/provider_unavailable'

const text = (selector: string) => host.querySelector(selector)?.textContent
const events = () =>
  [...host.querySelectorAll('[data-trouble-event]')].map((e) => e.textContent)
const press = () => act(async () => host.querySelector('button')?.click())

it('is one line that says how often and since when, and lists each on a click', async () => {
  const row = await show(
    [failure(2, DOWN, '503 first'), failure(5, DOWN, '503 second')],
    true,
  )
  expect(row.dataset.trouble).toBe('holding')
  expect(text('button')).toMatch(
    /is down right now.*trying again, 2 times since /,
  )
  expect(row.textContent).not.toContain('503')
  await press()
  expect(events()).toEqual([
    expect.stringMatching(/503 first.*provider_unavailable/),
    expect.stringContaining('503 second'),
  ])
})

it('stays a line once an answer got through, also where the person had to act', async () => {
  const row = await show([
    failure(2, 'router/provider_auth_expired', '401'),
    answer,
  ])
  expect(row.dataset.trouble).toBe('over')
  expect(text('button')).toMatch(/didn’t accept the sign-in or key.*until /)
  expect(host.querySelector('[data-message-role="turn-failure"]')).toBeNull()
})

it('has the card in sight while the person has to do something, and each time above it', async () => {
  await show([failure(2, 'router/provider_auth_expired', '401 first')])
  expect(text('[data-message-role="turn-failure"]')).toContain('401 first')
  expect(host.querySelector('.chat-tool-group__head')).toBeNull()
  await show([
    failure(2, 'router/provider_auth_expired', '401 first'),
    failure(5, 'router/provider_auth_expired', '401 second'),
  ])
  expect(text('.chat-tool-group__head')).toMatch(/^2 times since /)
  expect(text('[data-message-role="turn-failure"]')).toContain('401 second')
  await press()
  expect(events()).toEqual([
    expect.stringMatching(/1:02.*401 first/),
    expect.stringMatching(/1:05.*401 second/),
  ])
})

it('says that nothing is tried any more, and keeps the whole card behind the click', async () => {
  const row = await show([failure(2, DOWN, '503')])
  expect(row.dataset.trouble).toBe('needs-you')
  expect(text('button')).toContain('not tried again')
  expect(host.querySelector('[data-message-next-actions]')).toBeNull()
  await press()
  expect(text('[data-message-next-actions]')).toContain('Try again')
  expect(text('[data-message-technical-details]')).toContain('bug report')
  expect(events()).toEqual([])
})

// Prevents: what somebody reads closing under them when the last try fails.
it('stays open when the last try fails', async () => {
  const twice = [failure(2, DOWN, '503 first'), failure(5, DOWN, '503 last')]
  await show(twice, true)
  await press()
  await show(twice)
  expect(events()).toHaveLength(2)
  expect(text('[data-message-role="turn-failure"]')).toContain('503 last')
})

it.each([
  ['router/stream_timeout', 'ran past the time limit'],
  ['router/ambiguous_model', 'couldn’t take the request'],
  ['router/not_configured', 'wasn’t set up'],
  ['router/stream_incomplete', 'broke off'],
])('says of %s what it was', async (code, words) => {
  await show([failure(2, code, 'x'), answer])
  expect(text('button')).toContain(words)
})

it('names a provider that no record names in the middle of a sentence', async () => {
  const failed = failure(2, 'router/stream_incomplete', 'x')
  failed.technicalDetails = { code: 'router/stream_incomplete' }
  await show([failed, answer])
  expect(text('button')).toContain('The reply from the provider broke off')
  await show([failed])
  expect(text('button')).toContain('Lost the connection to the provider')
})
