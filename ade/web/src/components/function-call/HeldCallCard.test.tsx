// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { HeldCall } from '@/lib/backend/types'
import { HeldCallCard, readable, SETTLE_MS } from './HeldCallCard'

const call: HeldCall = {
  sessionId: 's1',
  questionId: 'lm_1',
  header: 'Permission',
  functionId: 'email::send',
  what: 'Call email::send on laptop',
  input: '{"to":"petra@praxis.example"}',
  truncated: false,
  allow: 'Allow once',
  deny: 'Deny',
}

let root: Root
let host: HTMLDivElement
const onAnswer = vi.fn(async () => {})
const show = (shown: HeldCall) =>
  act(async () =>
    root.render(
      <HeldCallCard
        key={shown.questionId}
        messageId="m1"
        call={shown}
        onAnswer={onAnswer}
      />,
    ),
  )
const button = (name: RegExp) =>
  [...host.querySelectorAll('button')].find((b) =>
    name.test(b.textContent ?? ''),
  )
const click = (name: RegExp) => act(async () => button(name)?.click())
const settle = () =>
  act(async () => {
    vi.advanceTimersByTime(SETTLE_MS)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  onAnswer.mockClear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
})

it('shows the function, where it runs and the whole request, open', async () => {
  await show(call)
  expect(host.textContent).toContain('Call email::send on laptop')
  expect(host.textContent).toContain('email::send')
  expect(host.querySelector('pre')?.textContent).toBe(call.input)
  expect(host.textContent).toContain('Asked by the conversation’s limits')
})

it('has "always" only when the card has it', async () => {
  await show(call)
  expect(host.querySelectorAll('button')).toHaveLength(2)
  // The chat's own commands find the choices by this.
  const command = () =>
    host.querySelector('[data-message-action="always-allow"]')
  expect(command()).toBeNull()
  await show({ ...call, always: 'Always allow this here' })
  expect(button(/^Always allow this here$/)).toBeDefined()
  expect(command()).toBe(button(/^Always allow this here$/))
})

it('cannot be approved when the request is not whole', async () => {
  await show({ ...call, always: 'Always allow this here', truncated: true })
  await settle()
  expect(host.textContent).toContain('too long to show whole')
  expect(
    [...host.querySelectorAll('button')].map((b) => b.textContent),
  ).toEqual(['deny'])
})

it('takes no click in its first second, and one answer', async () => {
  await show(call)
  await click(/^approve$/)
  expect(onAnswer).not.toHaveBeenCalled()
  await settle()
  await click(/^approve$/)
  await click(/^deny$/)
  expect(onAnswer).toHaveBeenCalledExactlyOnceWith('allow')
  // The next card in the same place starts from the beginning.
  await show({ ...call, questionId: 'lm_2' })
  await click(/^approve$/)
  expect(onAnswer).toHaveBeenCalledOnce()
})

it('says when the answer did not arrive, and takes another', async () => {
  onAnswer.mockRejectedValueOnce(new Error('engine away'))
  await show(call)
  await settle()
  await click(/^approve$/)
  expect(host.querySelector('[role=alert]')?.textContent).toBe('engine away')
  await click(/^deny$/)
  expect(onAnswer).toHaveBeenLastCalledWith('deny')
})

it('writes out what would not show', () => {
  expect(readable('a\u202eb\u200bc\nd é')).toBe('a\\u202eb\\u200bc\nd é')
  expect(readable('a\u3164b\ufe0fc')).toBe('a\\u3164b\\ufe0fc')
  expect(readable('a\u{e0041}b')).toBe('a\\u{e0041}b')
})

it('writes it out wherever the card shows text', async () => {
  await show({
    ...call,
    what: 'Call email\u3164::send',
    functionId: 'email\u200b::send',
    always: 'Always\u{e0041} allow',
  })
  expect(host.textContent).toContain('Call email\\u3164::send')
  expect(host.textContent).toContain('email\\u200b::send')
  expect(button(/^Always\\u\{e0041\} allow$/)).toBeDefined()
  expect(host.querySelector('section')?.getAttribute('aria-label')).toBe(
    'action required for email\\u200b::send',
  )
})

it('shows its text in the order it is written', async () => {
  await show(call)
  const line = (text: string) =>
    [...host.querySelectorAll('p')].find((p) => p.textContent === text)
  for (const shown of [
    line(call.what),
    line(call.functionId),
    host.querySelector('pre'),
  ]) {
    expect(shown?.classList.contains('written-order')).toBe(true)
  }
  // jsdom applies no stylesheet: the class has to say it.
  const css = readFileSync('src/index.css', 'utf8')
  expect(css).toMatch(
    /@utility written-order \{\s*direction: ltr;\s*unicode-bidi: bidi-override;\s*\}/,
  )
})

it('says so when the request is longer than its box', async () => {
  await show(call)
  expect(host.textContent).not.toContain('Scroll to read all of it.')
  const height = vi
    .spyOn(Element.prototype, 'scrollHeight', 'get')
    .mockReturnValue(900)
  await show({ ...call, questionId: 'lm_2' })
  expect(host.textContent).toContain('Scroll to read all of it.')
  height.mockRestore()
})
