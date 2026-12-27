import { describe, expect, it } from 'vitest'
import type { Message, UserMessage } from '@/types/chat'
import { type FolderProblem, isAnswered, isSettled } from './lost-folder'

const lost: FolderProblem = {
  dir: '/work/main',
  message: 'repo is gone. The chat works here now.',
  moved: true,
  at: 10,
}
const wrote = (
  createdAt: number,
  more: Partial<UserMessage> = {},
): Message => ({
  id: `e${createdAt}`,
  role: 'user',
  content: 'Go on',
  createdAt,
  ...more,
})
const replied = (createdAt: number): Message => ({
  id: `e${createdAt}`,
  role: 'assistant',
  content: 'Done',
  createdAt,
})

describe('a lost folder is settled', () => {
  it('by a message written after it was found, and for good by its answer', () => {
    expect(isSettled(lost, [wrote(5), replied(6)])).toBe(false)
    expect(isSettled(lost, [wrote(5), wrote(11)])).toBe(true)
    expect(isAnswered(lost, [wrote(5), wrote(11)])).toBe(false)
    expect(isAnswered(lost, [wrote(11), replied(12)])).toBe(true)
  })

  // Prevents: an older page of the chat, loaded later, that answers for somebody.
  it('not by older messages that are loaded later', () => {
    expect(isSettled(lost, [])).toBe(false)
    expect(isSettled(lost, [wrote(1), wrote(2)])).toBe(false)
  })

  it.each([
    'command',
    'notification',
    'reaction',
    'spawn',
    'validation',
  ] as const)('not by what nobody wrote: %s', (kind) => {
    expect(isSettled(lost, [wrote(5), wrote(11, { [kind]: true })])).toBe(false)
  })

  it('not by the message that found it, nor without any folder', () => {
    expect(isSettled({ ...lost, foundBy: 'e11' }, [wrote(11)])).toBe(false)
    expect(isSettled({ ...lost, dir: null }, [wrote(11)])).toBe(false)
  })
})
