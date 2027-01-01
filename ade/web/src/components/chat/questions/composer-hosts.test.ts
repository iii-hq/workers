import { expect, it, vi } from 'vitest'
import { ALL_HARNESS_CAPABILITIES } from '@/lib/harnesses'
import type { ComposerHost } from '../composer/host'
import { answerHost } from './composer-hosts'

const host = {
  chat: {
    capabilities: ALL_HARNESS_CAPABILITIES,
    blocked: false,
    autoFocus: true,
    showSuggestions: true,
    header: 'a quote',
  },
  draft: { initialText: 'the message' },
  send: {
    submit: vi.fn(),
    submitBlocked: true,
    holdSubmit: true,
    heldSends: { current: ['waits'] },
    claimDraftSend: () => 'decided',
  },
  queue: { messages: [{ id: 'm1' }] },
  editQueuedRequest: { id: 'm1', nonce: 1 },
} as unknown as ComposerHost

it('leaves everything that is about the message out of the answer box', () => {
  const submit = vi.fn()
  const answer = answerHost(host, {
    draft: { initialText: 'the answer' } as ComposerHost['draft'],
    focus: undefined,
    noSends: { heldSends: { current: [] }, claimDraftSend: () => undefined },
    placeholder: 'Type your answer',
    locked: false,
    takesFiles: false,
    actions: 'Submit',
    submit,
  })
  expect(answer.draft.initialText).toBe('the answer')
  expect(answer.chat).toMatchObject({
    showSuggestions: false,
    header: undefined,
    idlePlaceholder: 'Type your answer',
    capabilities: { attachments: false, compact: false },
  })
  expect(answer.queue).toBeUndefined()
  expect(answer.editQueuedRequest).toBeUndefined()
  expect(answer.send).toMatchObject({
    submit,
    submitBlocked: false,
    holdSubmit: false,
    heldSends: { current: [] },
    answerActions: 'Submit',
  })
  expect(answer.send.claimDraftSend()).toBeUndefined()
})
