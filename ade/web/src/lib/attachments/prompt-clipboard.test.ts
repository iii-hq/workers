// @vitest-environment jsdom
import { describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import {
  attachmentsFromPromptClipboard,
  hasPromptOffsets,
  PROMPT_CLIPBOARD_MIME,
  promptClipboardEntries,
  promptClipboardPayload,
  readPromptClipboard,
  writePromptClipboard,
} from './prompt-clipboard'

function transfer(): DataTransfer {
  const data = new Map<string, string>()
  return {
    setData: (type: string, value: string) => void data.set(type, value),
    getData: (type: string) => data.get(type) ?? '',
  } as unknown as DataTransfer
}

const chip = (over: Partial<Attachment> = {}): Attachment => ({
  id: 'chip-1',
  name: 'notes.txt',
  size: 5,
  type: 'text/plain',
  ...over,
})

describe('prompt clipboard', () => {
  it('writes no entry for a prompt without attachments', () => {
    expect(promptClipboardPayload([])).toBeNull()
  })

  it('round-trips the attachments through a clipboard', () => {
    const data = transfer()
    const payload = promptClipboardPayload(
      [
        chip({
          attachmentId: 'att-1',
          dataUrl: 'data:text/plain,hello',
          source: 'ide:/home/ann/notes.txt',
        }),
      ],
      'console-a',
    )
    if (!payload) throw new Error('expected a payload')
    writePromptClipboard(data, payload)
    expect(data.getData(PROMPT_CLIPBOARD_MIME)).not.toBe('')
    // Where the file lies stays in this tab.
    expect(data.getData(PROMPT_CLIPBOARD_MIME)).not.toContain('/home/ann')
    expect(readPromptClipboard(data)?.attachments).toEqual([
      {
        name: 'notes.txt',
        type: 'text/plain',
        size: 5,
        sessionId: 'console-a',
        attachmentId: 'att-1',
        dataUrl: 'data:text/plain,hello',
      },
    ])
  })

  it("carries each chip's place in the words, and drops a bad one", () => {
    const data = transfer()
    const payload = promptClipboardPayload([
      chip({ offset: 8 }),
      chip({ id: 'chip-2', name: 'b.txt' }),
    ])
    if (!payload) throw new Error('expected a payload')
    writePromptClipboard(data, payload)
    const read = readPromptClipboard(data)
    expect(read?.attachments.map((a) => a.offset)).toEqual([8, undefined])
    expect(read && hasPromptOffsets(read)).toBe(true)

    data.setData(
      PROMPT_CLIPBOARD_MIME,
      JSON.stringify({
        v: 1,
        token: 't',
        attachments: [{ name: 'a', type: 'text/plain', size: 1, offset: -2 }],
      }),
    )
    const older = readPromptClipboard(data)
    expect(older?.attachments[0]).not.toHaveProperty('offset')
    expect(older && hasPromptOffsets(older)).toBe(false)
  })

  it('answers every entry in its slot, null for one it cannot find', async () => {
    const found = await promptClipboardEntries(
      {
        v: 1,
        token: 'another-tab',
        attachments: [
          { name: 'gone.pdf', type: 'application/pdf', size: 9, offset: 0 },
          {
            name: 'a.txt',
            type: 'text/plain',
            size: 2,
            dataUrl: `data:text/plain;base64,${btoa('hi')}`,
            offset: 4,
          },
        ],
      },
      vi.fn(),
    )
    expect(found[0]).toBeNull()
    expect(found[1]?.name).toBe('a.txt')
    expect(found[1]).not.toHaveProperty('offset')
  })

  it('ignores a malformed entry', () => {
    const data = transfer()
    data.setData(PROMPT_CLIPBOARD_MIME, '{"v":2}')
    expect(readPromptClipboard(data)).toBeNull()
    data.setData(PROMPT_CLIPBOARD_MIME, 'not json')
    expect(readPromptClipboard(data)).toBeNull()
  })

  it('pastes the remembered files of a copy from this tab', async () => {
    const file = new File(['%PDF'], 'spec.pdf', { type: 'application/pdf' })
    const payload = promptClipboardPayload([
      chip({ name: 'spec.pdf', type: 'application/pdf', file }),
    ])
    if (!payload) throw new Error('expected a payload')
    const fetchStored = vi.fn()
    const [pasted] = await attachmentsFromPromptClipboard(payload, fetchStored)
    expect(fetchStored).not.toHaveBeenCalled()
    expect(pasted.file).toBe(file)
    expect(pasted.id).not.toBe('chip-1')
    expect(pasted.attachmentId).toBeUndefined()
  })

  it('pastes two files of one name under the names their chips had', async () => {
    const file = new File(['x'], 'image.png', { type: 'image/png' })
    const payload = promptClipboardPayload([
      chip({ name: 'image-2.png', type: 'image/png', file }),
      chip({ id: 'chip-2', name: 'image.png', type: 'image/png', file }),
    ])
    if (!payload) throw new Error('expected a payload')
    const pasted = await attachmentsFromPromptClipboard(payload, vi.fn())
    expect(pasted.map((a) => a.name)).toEqual(['image-2.png', 'image.png'])
  })

  it('fetches stored bytes for a copy made elsewhere', async () => {
    const fetchStored = vi.fn().mockResolvedValue({
      attachment: { name: 'notes.txt', mime: 'text/plain' },
      data: btoa('hello'),
    })
    const [pasted] = await attachmentsFromPromptClipboard(
      {
        v: 1,
        token: 'another-tab',
        attachments: [
          {
            name: 'notes.txt · 5 b',
            type: 'text/plain',
            size: 5,
            sessionId: 'console-a',
            attachmentId: 'att-1',
          },
        ],
      },
      fetchStored,
    )
    expect(fetchStored).toHaveBeenCalledWith({
      session_id: 'console-a',
      attachment_id: 'att-1',
      include_data: true,
    })
    expect(pasted.name).toBe('notes.txt')
    expect(await pasted.file?.text()).toBe('hello')
    expect(pasted.attachmentId).toBeUndefined()
  })

  it('falls back to the preview, and leaves out what it cannot find', async () => {
    const fetchStored = vi.fn().mockRejectedValue(new Error('store down'))
    const pasted = await attachmentsFromPromptClipboard(
      {
        v: 1,
        token: 'another-tab',
        attachments: [
          {
            name: 'a.txt',
            type: 'text/plain',
            size: 2,
            sessionId: 's',
            attachmentId: 'gone',
            dataUrl: `data:text/plain;base64,${btoa('hi')}`,
          },
          { name: 'b.pdf', type: 'application/pdf', size: 9 },
        ],
      },
      fetchStored,
    )
    expect(pasted.map((a) => a.name)).toEqual(['a.txt'])
    expect(await pasted[0].file?.text()).toBe('hi')
  })
})
