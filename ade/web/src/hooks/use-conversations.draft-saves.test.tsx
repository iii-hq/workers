// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  type UploadedAttachments,
  uploadAttachments,
} from '@/lib/attachments/store'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchTranscriptTail,
  getAttachment,
  getSession,
  listSessions,
  setSessionDraft,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment } from '@/types/chat'
import { type ConversationsApi, useConversations } from './use-conversations'

/** What the session holds of the composer after a slow or lost save. */

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
vi.mock('@/lib/sessions/api', async (original) => ({
  ...(await original<typeof import('@/lib/sessions/api')>()),
  listSessions: vi.fn(),
  getSession: vi.fn(),
  fetchTranscriptTail: vi.fn(),
  getAttachment: vi.fn(),
  setSessionDraft: vi.fn(),
}))
vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: vi.fn(),
}))
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: (_client: unknown, handlers: typeof news) => {
    news = handlers
    return () => {}
  },
  subscribeSessionTranscript: () => () => {},
}))

const ID = 's_1'
/** What the engine tells every browser. */
let news: { onDeleted: (event: { session_id: string }) => void }
let meta: SessionMeta
let api: ConversationsApi
let root: Root | null = null

function Probe() {
  api = useConversations(undefined, false, true)
  return null
}
/** A page of its own, as after a reload. */
async function boot() {
  if (root) await act(async () => root?.unmount())
  root = createRoot(document.createElement('div'))
  await act(async () => root?.render(<Probe />))
}
/** Stored under the chip's own name. */
const uploaded = (files: Attachment[]) =>
  ({
    uploaded: files.map(({ id, name, size, type }) => ({
      id,
      attachmentId: `stored-${id}`,
      name,
      size,
      type,
    })),
    failures: [],
  }) as never
const land = (text: string | null) => {
  meta = { ...meta, draft: text ?? undefined } as SessionMeta
  return {} as never
}
/** Past the half second a save waits for the next key. */
const later = () => act(async () => vi.advanceTimersByTimeAsync(500))
const write = async (text: string) => {
  await act(async () => api.setDraftText(ID, text))
  await later()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  localStorage.clear()
  meta = {
    session_id: ID,
    title: 'A chat',
    description: '',
    status: 'idle',
    metadata: {},
    created_at: 1,
    updated_at: 1,
    message_count: 1,
  }
  vi.mocked(getIiiClient).mockResolvedValue({
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  } as never)
  vi.mocked(listSessions).mockImplementation(async () => [{ ...meta }])
  vi.mocked(getSession).mockImplementation(async () => ({ ...meta }))
  vi.mocked(fetchTranscriptTail).mockResolvedValue({
    items: [],
    hasMore: false,
  })
  vi.mocked(setSessionDraft).mockImplementation(async (_id, text) => land(text))
  vi.mocked(uploadAttachments).mockImplementation(async (_id, files) =>
    uploaded(files),
  )
})

afterEach(async () => {
  await act(async () => root?.unmount())
  root = null
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('is empty after a message sent while its draft was still being saved', async () => {
  await boot()
  // One message went out before: the last thing saved is an empty draft.
  await write('first')
  await write('')
  let answer = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(
    (_id, text) =>
      new Promise((resolve) => {
        answer = () => resolve(land(text))
      }),
  )
  await write('second')
  // Sent: the composer is empty, and the save above still runs.
  await write('')
  await act(async () => answer())
  await later()
  expect(meta.draft).toBeUndefined()
  await boot()
  expect(api.getDraftText(ID)).toBeUndefined()
})

it('is empty after a message whose draft was saved although the call failed', async () => {
  await boot()
  await write('first')
  await write('')
  // The answer is lost, not the save.
  vi.mocked(setSessionDraft).mockImplementationOnce(async (_id, text) => {
    land(text)
    throw new Error('timed out')
  })
  await write('second')
  expect(meta.draft).toBe('second')
  await write('')
  expect(meta.draft).toBeUndefined()
  await boot()
  expect(api.getDraftText(ID)).toBeUndefined()
})

it('does not take an older draft of its own for the newest one', async () => {
  await boot()
  // The answer is lost, not the save: the session is read again soon.
  vi.mocked(setSessionDraft).mockImplementationOnce(async (_id, text) => {
    land(text)
    throw new Error('timed out')
  })
  await write('one')
  let answerSave = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(
    (_id, text) =>
      new Promise((resolve) => {
        answerSave = () => resolve(land(text))
      }),
  )
  await write('one two')
  // That read leaves before the second save lands, and answers after it.
  const older = { ...meta }
  let answerRead = () => {}
  vi.mocked(getSession).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answerRead = () => resolve(older)
      }),
  )
  await act(async () => vi.advanceTimersByTimeAsync(2_000))
  await act(async () => answerSave())
  await act(async () => answerRead())
  await later()
  expect(api.getDraftText(ID)).toBe('one two')
  expect(meta.draft).toBe('one two')
})

it('saves the same words once', async () => {
  await boot()
  await write('hello')
  await write('hello')
  expect(setSessionDraft).toHaveBeenCalledOnce()
})

const file = (id: string) => ({
  id,
  name: `${id}.txt`,
  size: 1,
  type: 'text/plain',
  file: new File(['x'], `${id}.txt`),
})
const attach = (id: string) =>
  act(async () => api.setDraftAttachments(ID, [file(id)]))
const saves = () => vi.mocked(setSessionDraft).mock.calls
const lost = async () => {
  throw new Error('timed out')
}

it('names a file again whose own save failed', async () => {
  await boot()
  vi.mocked(setSessionDraft).mockImplementationOnce(lost)
  await attach('plan')
  await later()
  await write('see the plan')
  expect(saves().at(-1)).toEqual([ID, 'see the plan', ['stored-plan']])
  // Once: from then on the session's own list stands.
  await write('see the plan.')
  expect(saves().at(-1)).toEqual([ID, 'see the plan.', undefined])
})

it('names a file whose save fails behind words already on their way', async () => {
  await boot()
  let fail: (error: Error) => void = () => {}
  vi.mocked(setSessionDraft).mockImplementationOnce(
    () =>
      new Promise((_resolve, reject) => {
        fail = reject
      }),
  )
  await attach('plan')
  await later()
  await write('see the plan')
  await act(async () => fail(new Error('timed out')))
  expect(saves().at(-1)).toEqual([ID, 'see the plan', ['stored-plan']])
})

describe('a file the session has lost', () => {
  /** What the session stores; it refuses a draft that names anything else. */
  let stored: Set<string>
  let copies: number
  beforeEach(() => {
    stored = new Set()
    copies = 0
    vi.mocked(uploadAttachments).mockImplementation(async (_id, files) => {
      const done = files.map(({ id, name }) => {
        copies += 1
        stored.add(`copy-${copies}`)
        return { id, name, attachmentId: `copy-${copies}` }
      })
      return { blocks: [], uploaded: done, failures: [] }
    })
    vi.mocked(setSessionDraft).mockImplementation(async (_id, text, ids) => {
      const lost = ids?.find((id) => !stored.has(id))
      if (lost)
        throw new Error(
          `session/invalid_request: unknown attachment ${lost}; upload it with session::put-attachment first`,
        )
      return land(text)
    })
  })
  const chips = () => api.getDraftAttachments(ID) ?? []
  /** Deleted from the draft, and with it the stored copy; then undone. */
  const deleteAndUndo = async (between: () => Promise<unknown> = later) => {
    const [chip] = chips()
    await act(async () => api.setDraftAttachments(ID, [], { reason: 'remove' }))
    stored.clear()
    await between()
    await act(async () => api.setDraftAttachments(ID, [chip]))
    await later()
    await later()
  }
  const named = () => saves().flatMap(([, , ids]) => (ids ? [ids] : []))

  it.each([
    ['before anything was saved', async () => {}],
    ['later', later],
  ])('is stored again after an undo that comes %s', async (_when, between) => {
    await boot()
    await attach('plan')
    await later()
    await deleteAndUndo(between)
    expect(chips().map((a) => a.attachmentId)).toEqual(['copy-2'])
    expect(named().at(-1)).toEqual(['copy-2'])
  })

  it('is stored again every time, also after a try that failed', async () => {
    await boot()
    await attach('plan')
    await later()
    await deleteAndUndo()
    await deleteAndUndo()
    expect(chips()[0].attachmentId).toBe('copy-3')
    // The composer still has the chip as it was before the store failed.
    const [before] = chips()
    vi.mocked(uploadAttachments).mockResolvedValueOnce({
      blocks: [],
      uploaded: [],
      failures: [],
    })
    await deleteAndUndo()
    expect(chips()[0].attachmentId).toBeUndefined()
    await act(async () => api.setDraftAttachments(ID, [before]))
    await later()
    expect(chips()[0].attachmentId).toBe('copy-4')
    expect(named().at(-1)).toEqual(['copy-4'])
  })

  it('is stored again too when it came with the session', async () => {
    stored.add('copy-0')
    meta = {
      ...meta,
      draft_attachments: [
        {
          attachment_id: 'copy-0',
          name: 'plan.txt',
          size: 1,
          mime: 'text/plain',
        },
      ],
    } as unknown as SessionMeta
    await boot()
    // What the chat does when it opens: the chip gets its bytes.
    await act(async () =>
      api.setDraftAttachments(
        ID,
        chips().map((chip) => ({ ...chip, file: new File(['x'], chip.name) })),
        { reason: 'hydrate' },
      ),
    )
    await deleteAndUndo(async () => {
      await later()
      await later()
    })
    expect(named().at(-1)).toEqual(['copy-1'])
  })

  it('takes no words with it, and is stored again', async () => {
    await boot()
    await attach('plan')
    await later()
    await deleteAndUndo()
    await write('see the plan')
    expect(meta.draft).toBe('see the plan')
    expect(named().at(-1)).toEqual(['copy-2'])
  })

  it('without its bytes says so at its chip, is refused once, and holds the page', async () => {
    await boot()
    await attach('plan')
    await later()
    const [{ file: _bytes, ...chip }] = chips()
    await act(async () => api.setDraftAttachments(ID, [], { reason: 'remove' }))
    stored.clear()
    await act(async () => api.setDraftAttachments(ID, [chip]))
    await write('see the plan')
    expect(meta.draft).toBe('see the plan')
    expect(chips()).toMatchObject([
      {
        attachmentId: undefined,
        notInDraft: expect.stringContaining('session'),
      },
    ])
    // What the composer is told is the same.
    expect(
      api.conversations.find((c) => c.id === ID)?.draftAttachments,
    ).toEqual(chips())
    await later()
    vi.mocked(setSessionDraft).mockClear()
    await write('see the plan.')
    expect(saves()).toEqual([[ID, 'see the plan.', undefined]])

    await expect(act(async () => api.saveDrafts())).rejects.toThrow(
      '“plan.txt” is not in the draft of “A chat” any more',
    )
    await act(async () => api.setDraftAttachments(ID, [], { reason: 'remove' }))
    await expect(api.saveDrafts()).resolves.toBeUndefined()
  })

  it('is a new case each time, however quickly it is removed and undone', async () => {
    await boot()
    await attach('plan')
    await later()
    // The second time before the draft was saved with the new copy.
    await deleteAndUndo(async () => {})
    const again = async () => {
      const [chip] = chips()
      await act(async () =>
        api.setDraftAttachments(ID, [], { reason: 'remove' }),
      )
      stored.clear()
      await act(async () => api.setDraftAttachments(ID, [chip]))
    }
    await again()
    await act(async () => vi.advanceTimersByTimeAsync(500))
    await again()
    await later()
    await later()
    expect(chips()[0].notInDraft).toBeUndefined()
    expect(named().at(-1)).toEqual([chips()[0].attachmentId])
    expect(stored.has(chips()[0].attachmentId ?? '')).toBe(true)
  })

  it('says nothing while it is being stored again', async () => {
    await boot()
    await attach('plan')
    await later()
    let store = () => {}
    vi.mocked(uploadAttachments).mockImplementationOnce(
      (_id, files) =>
        new Promise((resolve) => {
          store = () => {
            stored.add('copy-2')
            resolve({
              blocks: [],
              uploaded: files.map(({ id, name }) => ({
                id,
                name,
                attachmentId: 'copy-2',
              })),
              failures: [],
            })
          }
        }),
    )
    await deleteAndUndo()
    expect(chips()).toMatchObject([
      { attachmentId: undefined, notInDraft: undefined },
    ])
    await act(async () => store())
    await later()
    expect(named().at(-1)).toEqual(['copy-2'])
  })

  it('that never gets taken is stored once more, and then says so', async () => {
    await boot()
    await attach('plan')
    stored.clear()
    vi.mocked(uploadAttachments).mockClear()
    vi.mocked(uploadAttachments).mockImplementation(async (_id, files) => ({
      blocks: [],
      uploaded: files.map(({ id, name }) => ({
        id,
        name,
        attachmentId: 'never',
      })),
      failures: [],
    }))
    await later()
    await act(async () => vi.advanceTimersByTimeAsync(10_000))
    expect(uploadAttachments).toHaveBeenCalledOnce()
    expect(chips()[0].notInDraft).toContain('does not take it')
  })

  it('that can not be stored says why, until it is', async () => {
    await boot()
    vi.mocked(uploadAttachments).mockResolvedValueOnce({
      blocks: [],
      uploaded: [],
      failures: [{ name: 'plan.txt', reason: 'the disk is full' }],
    })
    await attach('plan')
    await later()
    expect(chips()[0].notInDraft).toBe('the disk is full')
    // Whatever is attached next tries it again.
    await act(async () => api.setDraftAttachments(ID, [...chips(), file('b')]))
    await later()
    expect(chips().map((a) => a.notInDraft)).toEqual([undefined, undefined])
    expect(named().at(-1)).toEqual(['copy-1', 'copy-2'])
  })

  describe('in a refusal that names none', () => {
    const refuseWithoutName = () => {
      vi.mocked(setSessionDraft).mockImplementation(async (_id, text, ids) => {
        if (ids?.some((id) => !stored.has(id)))
          throw new Error('session/invalid_request: no such attachment')
        return land(text)
      })
    }
    const two = async () => {
      await boot()
      await act(async () =>
        api.setDraftAttachments(ID, [file('plan'), file('map')]),
      )
      await later()
      expect(named().at(-1)).toEqual(['copy-1', 'copy-2'])
      refuseWithoutName()
      stored.delete('copy-1')
      await act(async () =>
        api.setDraftAttachments(ID, [...chips(), file('b')]),
      )
      await later()
      await later()
      expect(chips().map((a) => a.notInDraft)).toEqual(
        chips().map(() => undefined),
      )
    }

    it('is asked for, and the only one stored again', async () => {
      vi.mocked(getAttachment).mockImplementation(
        async ({ attachment_id: id }) =>
          stored.has(id) ? ({ attachment: {} } as never) : null,
      )
      await two()
      expect(named().at(-1)).toEqual(['copy-4', 'copy-2', 'copy-3'])
    })

    it.each([
      [
        'when nobody can say',
        async ({ attachment_id: id }: { attachment_id: string }) => {
          if (id === 'copy-3') throw new Error('timed out')
          return stored.has(id) ? ({ attachment: {} } as never) : null
        },
      ],
      ['when each of them is there', async () => ({ attachment: {} }) as never],
    ])('is no file at all %s: the list is named again', async (_when, says) => {
      vi.mocked(getAttachment).mockImplementation(says)
      await boot()
      await act(async () =>
        api.setDraftAttachments(ID, [file('plan'), file('map')]),
      )
      await later()
      refuseWithoutName()
      stored.delete('copy-1')
      await act(async () =>
        api.setDraftAttachments(ID, [...chips(), file('b')]),
      )
      await later()
      vi.mocked(uploadAttachments).mockClear()
      await write('see the plan')
      expect(meta.draft).toBe('see the plan')
      const ids = ['copy-1', 'copy-2', 'copy-3']
      expect(chips()).toMatchObject(
        ids.map((attachmentId) => ({ attachmentId })),
      )
      expect(chips().filter((a) => a.notInDraft)).toEqual([])
      expect(uploadAttachments).not.toHaveBeenCalled()
      // Whatever was wrong is over: the next save has the list with it.
      vi.mocked(setSessionDraft).mockImplementation(async (_id, text) =>
        land(text),
      )
      await write('see the plan.')
      expect(saves().at(-1)).toEqual([ID, 'see the plan.', ids])
    })
  })
})

describe('every draft of the page, before the page goes', () => {
  const save = () => act(async () => api.saveDrafts())

  it('is saved without waiting for the next key', async () => {
    await boot()
    await act(async () => api.setDraftText(ID, 'half a sent'))
    await save()
    expect(meta.draft).toBe('half a sent')
  })

  it('has its files, also one that is still being stored', async () => {
    let stored = () => {}
    vi.mocked(uploadAttachments).mockImplementationOnce(
      (_id, files) =>
        new Promise((resolve) => {
          stored = () => resolve(uploaded(files))
        }),
    )
    await boot()
    await attach('plan')
    let done = false
    await act(async () => void api.saveDrafts().then(() => (done = true)))
    expect(done).toBe(false)
    await act(async () => stored())
    expect(done).toBe(true)
    expect(saves()).toEqual([[ID, null, ['stored-plan']]])
  })

  it('is tried once more when its save failed before', async () => {
    await boot()
    vi.mocked(setSessionDraft).mockImplementationOnce(lost)
    await write('hello')
    expect(meta.draft).toBeUndefined()
    await save()
    expect(meta.draft).toBe('hello')
  })

  it('says so when it cannot be saved', async () => {
    await boot()
    vi.mocked(setSessionDraft).mockImplementation(lost)
    await act(async () => api.setDraftText(ID, 'hello'))
    let why: unknown
    await act(async () => {
      why = await api.saveDrafts().catch((error) => error)
    })
    expect(String(why)).toContain('your draft could not be saved')
  })

  it('names the chat with a file that could not be stored', async () => {
    await boot()
    vi.mocked(uploadAttachments).mockImplementation(async () => ({
      ...(uploaded([]) as UploadedAttachments),
      failures: [{ name: 'plan.txt', error: 'full' }] as never,
    }))
    await attach('plan')
    let why: unknown
    await act(async () => {
      why = await api.saveDrafts().catch((error) => error)
    })
    expect(String(why)).toContain('A chat')
  })

  it('has the words written while it was being saved', async () => {
    await boot()
    let answer = () => {}
    vi.mocked(setSessionDraft).mockImplementationOnce(
      (_id, text) =>
        new Promise((resolve) => {
          answer = () => resolve(land(text))
        }),
    )
    await act(async () => api.setDraftText(ID, 'one'))
    let done = false
    await act(async () => void api.saveDrafts().then(() => (done = true)))
    await act(async () => api.setDraftText(ID, 'one two'))
    await act(async () => answer())
    expect(done).toBe(true)
    expect(meta.draft).toBe('one two')
  })

  it('is left alone where nobody wrote', async () => {
    meta = { ...meta, draft: 'from another window' } as SessionMeta
    await boot()
    await save()
    expect(setSessionDraft).not.toHaveBeenCalled()
  })

  it.each(['heard of', 'found out by the save'])(
    'is nothing to wait for in a chat deleted elsewhere: %s',
    async (how) => {
      await boot()
      vi.mocked(setSessionDraft).mockImplementation(lost)
      await write('hello')
      if (how !== 'heard of')
        vi.mocked(setSessionDraft).mockImplementation(async () => {
          throw new Error('session/not_found: session s_1 does not exist')
        })
      if (how === 'heard of')
        await act(async () => news.onDeleted({ session_id: ID }))
      await expect(save()).resolves.toBeUndefined()
    },
  )
})
