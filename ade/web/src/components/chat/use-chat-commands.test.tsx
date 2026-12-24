// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { claimDraftSend } from '@/lib/composer-insert'
import type { Attachment } from '@/types/chat'
import { useChatCommands } from './use-chat-commands'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

type Host = Parameters<typeof useChatCommands>[0]

let root: Root
let host: {
  [K in
    | 'openModelPicker'
    | 'showSideChat'
    | 'addToDraft'
    | 'giveBack'
    | 'warn']: ReturnType<typeof vi.fn<Host[K]>>
}
let current: ReturnType<typeof useChatCommands>

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  call.mockReset()
  call.mockResolvedValue({ session_id: 'side-1', meta: {} })
  host = {
    openModelPicker: vi.fn(),
    showSideChat: vi.fn(),
    addToDraft: vi.fn((_id, typed) => typed.text),
    giveBack: vi.fn(async () => {}),
    warn: vi.fn(),
  }
  root = createRoot(document.createElement('div'))
})

afterEach(async () => {
  await act(async () => root.unmount())
  claimDraftSend('side-1')
  vi.unstubAllGlobals()
})

async function chat(over: Partial<Host> = {}) {
  function Probe() {
    current = useChatCommands({
      conversationId: 'main',
      enabled: true,
      inSideChat: false,
      sideChats: true,
      hasReply: true,
      modelFixed: null,
      ...host,
      ...over,
    })
    return null
  }
  await act(async () => root.render(<Probe />))
}

/** Whether `text` was a command; it is carried out by then. */
async function run(text: string, attachments: Attachment[] = []) {
  const running = current.run({ text, attachments })
  await running
  return running !== null
}
const file = (over: Partial<Attachment> = {}): Attachment => ({
  id: 'f1',
  name: 'plan.pdf',
  size: 3,
  type: 'application/pdf',
  file: new File(['abc'], 'plan.pdf'),
  attachmentId: 'stored-in-main',
  offset: 12,
  ...over,
})

describe('/side', () => {
  it('opens a side chat and sends the words there, files included', async () => {
    await chat()
    expect(await run('/side why is it red?', [file()])).toBe(true)
    expect(call).toHaveBeenCalledWith('harness::side-chat::open', {
      session_id: 'main',
    })
    const [id, typed] = host.addToDraft.mock.calls[0]
    expect(id).toBe('side-1')
    expect(typed.text).toBe('why is it red?')
    // Stored again there, at its place in the words that are left.
    expect(typed.attachments).toEqual([
      expect.objectContaining({ name: 'plan.pdf', offset: 6 }),
    ])
    expect(typed.attachments[0]).not.toHaveProperty('attachmentId')
    expect(claimDraftSend('side-1')).toBe('why is it red?')
    expect(host.showSideChat).toHaveBeenCalledWith('side-1')
    expect(host.giveBack).not.toHaveBeenCalled()
  })

  it('opens an empty one for no words, under each of its names', async () => {
    await chat()
    for (const text of ['/side', '/BTW  ']) {
      expect(await run(text)).toBe(true)
      expect(claimDraftSend('side-1')).toBeUndefined()
    }
    expect(host.showSideChat).toHaveBeenCalledTimes(2)
  })

  // Prevents: a question lost, or sent to the main chat, when no side chat
  // could be opened.
  it('gives everything back and says why when it cannot open one', async () => {
    call.mockRejectedValue(
      new Error('handler error: {"code":"nothing_to_fork","message":"x"}'),
    )
    await chat()
    const typed = { text: '/side why?', attachments: [file()] }
    await current.run(typed)
    expect(host.giveBack).toHaveBeenCalledWith(typed)
    expect(host.warn).toHaveBeenCalledWith(
      expect.stringContaining('has none yet'),
    )
    expect(host.showSideChat).not.toHaveBeenCalled()
  })

  it('refuses a file whose bytes are not on the page', async () => {
    await chat()
    expect(await run('/side look', [file({ file: undefined })])).toBe(true)
    expect(call).not.toHaveBeenCalled()
    expect(host.giveBack).toHaveBeenCalled()
    expect(host.warn).toHaveBeenCalledWith(expect.stringContaining('plan.pdf'))
  })

  it('says why not before the first reply and in a side chat', async () => {
    for (const over of [{ hasReply: false }, { inSideChat: true }]) {
      await chat(over)
      const entry = current.commands.find((c) => c.command === '/side')
      expect(entry?.disabled).toBeTruthy()
      expect(await run('/side why?')).toBe(true)
      expect(host.warn).toHaveBeenLastCalledWith(entry?.disabled)
    }
    expect(host.giveBack).toHaveBeenCalledTimes(2)
    expect(call).not.toHaveBeenCalled()
  })
})

describe('/model', () => {
  it('opens the picker, and leaves what was written beside it', async () => {
    await chat()
    expect(await run('/model')).toBe(true)
    expect(host.giveBack).not.toHaveBeenCalled()
    expect(await run('/model fix the build')).toBe(true)
    expect(host.giveBack).toHaveBeenCalledWith({
      text: 'fix the build',
      attachments: [],
    })
    expect(host.openModelPicker).toHaveBeenCalledTimes(2)
  })

  it('says why the model stays', async () => {
    await chat({ modelFixed: 'Not now.' })
    expect(await run('/model')).toBe(true)
    expect(host.warn).toHaveBeenCalledWith('Not now.')
    expect(host.openModelPicker).not.toHaveBeenCalled()
  })
})

it('leaves every other message alone', async () => {
  await chat()
  for (const text of ['/sideways', 'use /side', '/usr/side', '/compact', '']) {
    expect(await run(text)).toBe(false)
  }
  await chat({ enabled: false })
  expect(await run('/side why?')).toBe(false)
  await chat({ sideChats: false })
  expect(await run('/side why?')).toBe(false)
  expect(current.commands.map((c) => c.command)).toEqual(['/model'])
})
