import { describe, expect, it } from 'vitest'
import {
  applyEntryUpsert,
  transcriptToMessages,
} from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { Attachment, Message } from '@/types/chat'
import { isAudioAttachment, reachedLabel, reachedReason } from './audio'
import { classifyAttachment, expandAttachments } from './index'

function attachment(name: string, type: string, attachmentId?: string) {
  const file = new File(['bytes'], name, { type })
  return { id: name, name, size: 5, type, file, attachmentId } as Attachment
}

const message: TranscriptItem = {
  entry_id: 'e_1',
  message: {
    role: 'user',
    timestamp: 1,
    content: [
      { type: 'text', text: 'hear this' },
      {
        type: 'file',
        attachment_id: 'a_1',
        name: 'memo.m4a',
        mime: 'audio/mp4',
        size: 5,
      },
      {
        type: 'file',
        attachment_id: 'a_2',
        name: 'memo-2.m4a',
        mime: 'audio/mp4',
        size: 5,
      },
    ],
  },
} as TranscriptItem

const entry = (
  id: string,
  attachment_id: unknown,
  sent_as: unknown,
  why?: unknown,
) =>
  ({
    entry_id: id,
    custom: {
      custom_type: 'recording',
      data: { attachment_id, sent_as, why },
    },
  }) as TranscriptItem

const labels = (messages: Message[]) =>
  messages.map((m) =>
    m.role === 'user' ? m.attachments?.map(reachedLabel) : m.role,
  )

describe('a recording', () => {
  it('is known by its type, or by its name when the type says nothing', () => {
    expect(isAudioAttachment(attachment('a', 'audio/x-m4a'))).toBe(true)
    expect(isAudioAttachment(attachment('memo.MP3', ''))).toBe(true)
    expect(isAudioAttachment(attachment('memo.mp3', 'text/plain'))).toBe(false)
    expect(classifyAttachment(attachment('a.wav', 'audio/wav'))).toBe('audio')
  })

  it('adds no words of the app once it is stored, and says so when it is not', async () => {
    const stored = attachment('memo.wav', 'audio/wav', 'a_1')
    expect(await expandAttachments([stored])).toEqual({
      blocks: [],
      images: [],
      read: [],
      failures: [],
    })
    const lost = await expandAttachments([attachment('memo.wav', 'audio/wav')])
    expect(lost.failures).toHaveLength(1)
    expect(lost.blocks).toHaveLength(1)
  })

  it('says on its own chip how it reached the model', () => {
    const read = transcriptToMessages([
      message,
      entry('e_2', 'a_1', 'recording'),
      entry('e_3', 'a_2', 'none'),
    ])
    expect(labels(read)).toEqual([['Sent as a recording', 'Not transcribed']])
    // the last word counts, and the message read again keeps it
    const later = applyEntryUpsert(read, entry('e_4', 'a_1', 'transcript'))
    const again = applyEntryUpsert(later, message)
    expect(labels(again)).toEqual([['Sent as a transcript', 'Not transcribed']])
  })

  it('says why there is no transcript, and only for a reason it knows', () => {
    const reasons = (messages: Message[]) =>
      messages.map(
        (m) => m.role === 'user' && m.attachments?.map(reachedReason),
      )
    const read = transcriptToMessages([
      message,
      entry('e_2', 'a_1', 'none', 'no_words'),
      entry('e_3', 'a_2', 'none', 'toString'),
    ])
    const words = 'No words were heard in it.'
    expect(reasons(read)).toEqual([[words, undefined]])
    expect(reasons(applyEntryUpsert(read, message))).toEqual([
      [words, undefined],
    ])
    const later = applyEntryUpsert(read, entry('e_4', 'a_1', 'transcript'))
    expect(reasons(later)).toEqual([[undefined, undefined]])
  })

  it('draws nothing for an entry it cannot place or read', () => {
    const read = transcriptToMessages([message])
    for (const odd of [
      entry('e_2', 'a_9', 'recording'),
      entry('e_2', 'a_1', 'toString'),
      entry('e_2', 7, 'none'),
    ]) {
      expect(labels(applyEntryUpsert(read, odd))).toEqual([
        [undefined, undefined],
      ])
    }
  })
})
