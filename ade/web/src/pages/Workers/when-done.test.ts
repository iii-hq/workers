import { expect, it } from 'vitest'
import type { DeclaredContainer } from './compose-api'
import { type Pending, pendingText, pins, pinUpdate } from './when-done'

const ide: DeclaredContainer = {
  name: 'ide',
  ref: 'registry.example/ide',
  source: 'package',
  version: 'latest',
  resolved: '3.0.0',
  environment: [],
  start_after: [],
  run: null,
}
const status: Pending = {
  id: 'one',
  phase: 'waiting',
  since_ms: 1,
  error: null,
  request: { operation: 'restart', workers: ['ide'] },
  counts: { chats: 2, waiting: 1, commands: 1, terminals: 2, unread: false },
}

// Prevents a moving channel or a renamed container from changing what gets installed.
it('pins the release shown even for a downgrade and refuses selectors and aliases', () => {
  const change = pinUpdate(['ide'], [ide], () => '1.0.0-next.1')
  expect(change).toEqual({
    operation: 'set-versions',
    workers: ['ide'],
    versions: { ide: { package: ide.ref, version: '1.0.0-next.1' } },
  })
  expect(change && pins(change)).toBe('ide 1.0.0-next.1')
  for (const target of [null, 'latest', 'next', '^1.0.0'])
    expect(pinUpdate(['ide'], [ide], () => target)).toBeUndefined()
  expect(
    pinUpdate(['ide'], [{ ...ide, ref: 'other' }], () => '1.0.0'),
  ).toBeUndefined()
})

// Prevents a question or an unread check from disappearing behind the chat count.
it('says what holds the change and what will close', () => {
  expect(pendingText(status)).toEqual({
    now: 'Restart now',
    text: 'Restarts ide when 2 chats are done. 1 of them waits for your answer. 1 background command may stop. You lose its output and Stop button. 2 open terminals close.',
  })
  expect(
    pendingText({
      ...status,
      counts: { chats: 0, waiting: 0, commands: 0, terminals: 0, unread: true },
    }).text,
  ).toContain("Couldn't check everything")
})

// Prevents a change in progress or a refusal from reading like a waiting change.
it('names the running or failed action', () => {
  const request = pinUpdate(['ide'], [ide], () => '1.2.3')
  if (!request) throw new Error('No update')
  expect(pendingText({ ...status, request, phase: 'running' }).text).toContain(
    'Updating now',
  )
  expect(
    pendingText({
      ...status,
      request,
      phase: 'failed',
      error: 'The file changed.',
    }).text,
  ).toContain('The file changed.')
  expect(
    pendingText({ ...status, request: { operation: 'stop', workers: ['ide'] } })
      .now,
  ).toBe('Stop now')
})
