import { describe, expect, it } from 'vitest'
import type { Conversation, Message } from '@/types/chat'
import { shouldShowFolderRow } from './folder-row'

type Input = Parameters<typeof shouldShowFolderRow>[0]

const said: Message = { id: 'm', role: 'user', content: 'Hi', createdAt: 1 }
const notice: Message = {
  id: 'n',
  role: 'system',
  content: 'could not send',
  createdAt: 1,
}

const shows = (
  chat: Partial<Conversation>,
  rest: Partial<Omit<Input, 'chat'>> = {},
) =>
  shouldShowFolderRow({
    chat: { messages: [], ...chat },
    awaitingSetup: false,
    undecided: false,
    folderProblem: false,
    folderMissing: false,
    ...rest,
  })

describe('shouldShowFolderRow', () => {
  it('shows for a new chat', () => {
    expect(shows({ draft: true })).toBe(true)
    // A session that was made, but never got a message.
    expect(shows({ started: false })).toBe(true)
  })

  it('goes with the first message, and for a chat that has started', () => {
    expect(shows({ draft: true, messages: [said] })).toBe(false)
    expect(shows({ started: false, messages: [said] })).toBe(false)
    expect(shows({ started: true })).toBe(false)
  })

  it('stays when the first message was refused', () => {
    expect(shows({ draft: true, messages: [notice] })).toBe(true)
    expect(shows({ messages: [notice] })).toBe(true)
  })

  it('waits until it is known whether the chat has started', () => {
    expect(shows({}, { undecided: true })).toBe(false)
    // A draft has nothing to load.
    expect(shows({ draft: true }, { undecided: true })).toBe(true)
  })

  it('counts an imported chat without a turn as new', () => {
    const chat = { started: true, messages: [said] }
    expect(shows(chat, { awaitingSetup: true })).toBe(true)
    expect(shows(chat, { awaitingSetup: true, undecided: true })).toBe(false)
  })

  it("leaves a sub-agent's folder to whoever started it", () => {
    expect(shows({ parentId: 'p' })).toBe(false)
    expect(shows({ spawnedBy: {} as Conversation['spawnedBy'] })).toBe(false)
  })

  it("comes back for a folder that can't be reached", () => {
    const chat = { started: true, messages: [said] }
    expect(shows(chat, { folderProblem: true })).toBe(true)
  })

  // Prevents: a row beside the notice that asks the same.
  it('leaves a folder that is gone to the notice, in a chat that is still new too', () => {
    expect(shows({ messages: [notice] }, { folderMissing: true })).toBe(false)
    expect(
      shows(
        { started: true, messages: [said] },
        { folderMissing: true, awaitingSetup: true },
      ),
    ).toBe(false)
  })
})
