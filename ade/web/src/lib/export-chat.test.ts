import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ call: vi.fn(), copyText: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mocks.call }),
}))
vi.mock('@/lib/clipboard', () => ({ copyTextToClipboard: mocks.copyText }))

import type { Conversation } from '@/types/chat'
import { copyChat } from './export-chat'

const chat: Conversation = {
  id: 's1',
  title: 'A chat',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}

beforeEach(() => {
  mocks.call.mockReset().mockResolvedValue({
    messages: [
      {
        entry_id: 'e1',
        message: {
          role: 'user',
          content: [{ type: 'text', text: 'hello' }],
          timestamp: 1,
        },
      },
    ],
  })
  mocks.copyText.mockReset().mockResolvedValue(true)
})
afterEach(() => vi.unstubAllGlobals())

/** A clipboard that takes promises, as browsers with ClipboardItem do. */
function stubClipboard(write: (items: unknown[]) => Promise<void>) {
  vi.stubGlobal('navigator', { clipboard: { write } })
  vi.stubGlobal(
    'ClipboardItem',
    class {
      constructor(readonly items: Record<string, Promise<Blob>>) {}
    },
  )
}

describe('copyChat', () => {
  it('starts the write in the click, before the chat is read', async () => {
    let written: Promise<Blob> | undefined
    const write = vi.fn(async (items: unknown[]) => {
      written = (items[0] as { items: Record<string, Promise<Blob>> }).items[
        'text/plain'
      ]
      await written
    })
    stubClipboard(write)
    const copying = copyChat(chat)
    expect(write).toHaveBeenCalledTimes(1)
    await copying
    expect(await (await written)?.text()).toContain('## User\nhello')
    expect(mocks.copyText).not.toHaveBeenCalled()
  })

  it('copies the plain way where the browser takes no promise', async () => {
    stubClipboard(() => Promise.reject(new Error('NotAllowedError')))
    await copyChat(chat)
    expect(mocks.copyText).toHaveBeenCalledWith(
      expect.stringContaining('hello'),
    )
  })

  it('says so when the browser refuses', async () => {
    vi.stubGlobal('navigator', {})
    mocks.copyText.mockResolvedValue(false)
    await expect(copyChat(chat)).rejects.toThrow('did not allow copying')
  })

  it('names the read that failed, not the clipboard', async () => {
    mocks.call.mockRejectedValue(new Error('engine offline'))
    stubClipboard(async (items) => {
      await (items[0] as { items: Record<string, Promise<Blob>> }).items[
        'text/plain'
      ]
    })
    await expect(copyChat(chat)).rejects.toThrow('engine offline')
    expect(mocks.copyText).not.toHaveBeenCalled()
  })
})
