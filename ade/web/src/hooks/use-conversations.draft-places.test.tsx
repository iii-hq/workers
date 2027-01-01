// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  deleteAttachment,
  fetchTranscriptTail,
  getSession,
  listSessions,
  putAttachment,
  type SetDraftResponse,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'

/** The places of a draft's files, in the draft the session keeps. */

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  putAttachment: vi.fn(),
  deleteAttachment: vi.fn(),
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: () => () => {},
  subscribeSessionTranscript: () => () => {},
}))

const id = 'chat'
const meta: SessionMeta = {
  session_id: id,
  title: 'Chat',
  description: '',
  status: 'done',
  metadata: {},
  created_at: 1,
  updated_at: 2,
  message_count: 1,
  draft: 'compare @attachment(id="a_1") with that',
  draft_attachments: [
    {
      attachment_id: 'a_1',
      session_id: id,
      name: 'plan.txt',
      mime: 'text/plain',
      size: 1,
      sha256: '',
      created_at: 1,
    },
  ],
}

/** The draft the session holds, and the files it stores: as the worker, it
 *  refuses a list that names any other. */
let there: { text: string; files: string[] }
let stored: Set<string>
const lose = (file: string) => {
  stored.delete(file)
  there.files = there.files.filter((one) => one !== file)
}

let api: ConversationsApi
let root: Root

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockResolvedValue([meta])
  vi.mocked(getSession).mockResolvedValue(meta)
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  there = { text: meta.draft ?? '', files: ['a_1'] }
  stored = new Set(['a_1'])
  vi.mocked(deleteAttachment).mockImplementation(
    async ({ attachment_id }) => lose(attachment_id) as never,
  )
  vi.mocked(setSessionDraft).mockImplementation(async (_id, text, ids) => {
    const lost = ids?.find((one) => !stored.has(one))
    if (lost)
      throw new Error(`session/invalid_request: unknown attachment ${lost}`)
    there = { text: text ?? '', files: ids ?? there.files }
    const attachments = there.files.map((attachment_id) => ({ attachment_id }))
    return { draft: text, attachments } as SetDraftResponse
  })
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Probe />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

/** What the session was last told to keep. */
const kept = () => vi.mocked(setSessionDraft).mock.lastCall
/** A save waits half a second for more. */
const saved = (check: () => void) => vi.waitFor(check, { timeout: 5000 })
const chips = () => api.getDraftAttachments(id) ?? []

/** The composer opens: it takes the chips into its text. */
const open = () =>
  act(async () => {
    const bare = chips().map(({ offset: _, ...chip }): Attachment => {
      void _
      return chip
    })
    api.setDraftAttachments(id, bare, { reason: 'hydrate' })
  })

// Prevents: a letter typed here takes the places out of a draft the iii app
// shares.
it('stay when a letter is typed', async () => {
  expect(api.getDraftText(id)).toBe('compare  with that')
  await open()
  await act(async () =>
    api.setDraftText(id, 'compare  with that!', new Map([['a_1', 8]])),
  )
  await saved(() =>
    // Without the list, which nobody changed here.
    expect(kept()).toEqual([
      id,
      'compare @attachment(id="a_1") with that!',
      undefined,
    ]),
  )
})

// Prevents: a letter typed here drops a file from there.
it('stay without a word about the files, which another browser added to', async () => {
  await open()
  stored.add('a_2')
  there.files.push('a_2')
  const places = new Map([['a_1', 8]])
  await act(async () => api.setDraftText(id, 'compare  with that!', places))
  await saved(() => expect(there.text).toContain('that!'))
  expect(there.files).toEqual(['a_1', 'a_2'])
})

it('are saved when only they have changed', async () => {
  await open()
  const text = 'compare  with that'
  await act(async () => api.setDraftText(id, text, new Map([['a_1', 8]])))
  await act(async () => api.setDraftText(id, text, new Map([['a_1', 13]])))
  await saved(() =>
    expect(there.text).toBe('compare  with @attachment(id="a_1") that'),
  )
})

describe('a file the session has lost', () => {
  const type = (text: string) =>
    act(async () => api.setDraftText(id, text, new Map([['a_1', 8]])))

  it('brought back with its old copy, takes no words with it', async () => {
    await open()
    const [chip] = chips()
    await act(async () => api.setDraftAttachments(id, [], { reason: 'remove' }))
    await saved(() => expect(kept()?.[2]).toEqual([]))
    await act(async () =>
      api.setDraftAttachments(id, [chip], { reason: 'attach' }),
    )
    await type('compare  with that, and go on')
    await saved(() => expect(there.text).toBe('compare  with that, and go on'))
    await type('compare  with that, and go on writing')
    await saved(() =>
      expect(there).toEqual({
        text: 'compare  with that, and go on writing',
        files: [],
      }),
    )
  })

  it('brought back with its bytes, is stored again in its place', async () => {
    vi.mocked(putAttachment).mockImplementation(async () => {
      stored.add('a_new')
      return {
        block: {
          type: 'file',
          attachment_id: 'a_new',
          name: 'plan.txt',
          mime: 'text/plain',
          size: 1,
        },
      } as never
    })
    await open()
    const [{ attachmentId: _, ...bare }] = chips()
    void _
    const file = new File(['x'], 'plan.txt', { type: 'text/plain' })
    await act(async () => api.setDraftAttachments(id, [], { reason: 'remove' }))
    await act(async () =>
      api.setDraftAttachments(id, [{ ...bare, file }], { reason: 'attach' }),
    )
    await type('compare  with that, and go on')
    await saved(() =>
      expect(there).toEqual({
        text: 'compare @attachment(id="a_new") with that, and go on',
        files: ['a_new'],
      }),
    )
  })

  it('deleted from another tab, takes no words with it and leaves no mark', async () => {
    await open()
    lose('a_1')
    await type('compare  with that, and go on')
    await saved(() =>
      expect(there).toEqual({
        text: 'compare  with that, and go on',
        files: [],
      }),
    )
  })

  it('costs the other files neither their places nor themselves', async () => {
    await open()
    stored.add('a_2')
    const second: Attachment = {
      id: 'a_2',
      name: 'new.txt',
      size: 1,
      type: 'text/plain',
      attachmentId: 'a_2',
    }
    lose('a_1')
    await act(async () => {
      api.setDraftAttachments(id, [...chips(), second], { reason: 'attach' })
      const places = new Map([
        ['a_1', 8],
        ['a_2', 18],
      ])
      api.setDraftText(id, 'compare  with that', places)
    })
    await saved(() =>
      expect(there).toEqual({
        text: 'compare  with that @attachment(id="a_2")',
        files: ['a_2'],
      }),
    )
  })

  it('is no reason to save again what did not get there at all', async () => {
    await open()
    vi.mocked(setSessionDraft).mockClear()
    vi.mocked(setSessionDraft).mockRejectedValueOnce(new Error('timed out'))
    await type('compare  with that!')
    await saved(() => expect(setSessionDraft).toHaveBeenCalledOnce())
    await act(async () => {})
    expect(setSessionDraft).toHaveBeenCalledOnce()
    await type('compare  with that!!')
    await saved(() => expect(there.text).toContain('that!!'))
  })
})

it('are there when the chat is opened again, typed in or not', async () => {
  await open()
  expect(chips().map(({ offset }) => offset)).toEqual([8])
  await act(async () => api.setDraftText(id, 'so ', new Map([['a_1', 3]])))
  expect(chips().map(({ offset }) => offset)).toEqual([3])
})

it('come in once a new file is stored', async () => {
  stored.add('a_2')
  vi.mocked(putAttachment).mockResolvedValue({
    block: {
      type: 'file',
      attachment_id: 'a_2',
      name: 'new.txt',
      mime: 'text/plain',
      size: 1,
    },
  } as never)
  await open()
  const added: Attachment = {
    id: 'new',
    name: 'new.txt',
    size: 1,
    type: 'text/plain',
    file: new File(['x'], 'new.txt', { type: 'text/plain' }),
  }
  await act(async () => {
    api.setDraftAttachments(id, [...chips(), added], { reason: 'attach' })
    const places = new Map([
      ['a_1', 8],
      ['new', 18],
    ])
    api.setDraftText(id, 'compare  with that', places)
  })
  await saved(() =>
    expect(kept()).toEqual([
      id,
      'compare @attachment(id="a_1") with that @attachment(id="a_2")',
      ['a_1', 'a_2'],
    ]),
  )
})

it('are gone with the message', async () => {
  await open()
  await act(async () => {
    api.setDraftText(id, '')
    api.setDraftAttachments(id, [], { reason: 'submit' })
  })
  await saved(() => expect(kept()).toEqual([id, null, []]))
})

// Prevents: a place from before, in words that were typed since: inside a word.
it('hold only in the words they were counted in', async () => {
  await open()
  const typed = 'Hey, please compare  with that'
  await act(async () => {
    api.setDraftText(id, typed, new Map([['a_1', 20]]))
    // The bytes arrive, and an action adds a line.
    api.setDraftAttachments(id, chips(), { reason: 'hydrate' })
    api.setDraftText(id, `${typed}\n\nAnd fix it.`)
  })
  await saved(() =>
    expect(kept()?.[1]).toBe(
      'Hey, please compare @attachment(id="a_1") with that\n\nAnd fix it.',
    ),
  )
  await act(async () => api.setDraftText(id, 'Something else'))
  expect(chips().map(({ offset }) => offset)).toEqual([undefined])
  await saved(() => expect(kept()?.[1]).toBe('Something else'))
})

it('are in a draft that was never opened here', async () => {
  await act(async () => api.setDraftText(id, 'compare  with that, please'))
  await saved(() =>
    expect(kept()?.[1]).toBe('compare @attachment(id="a_1") with that, please'),
  )
})
