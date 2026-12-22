import { describe, expect, it } from 'vitest'
import { noticeFrom } from '../src/page/memory-data'

const ready = { state: 'ready' }

describe('noticeFrom', () => {
  it('is silent while both features run or are off by choice', () => {
    expect(noticeFrom({ extraction: ready, embeddings: ready })).toBeNull()
    expect(noticeFrom({ extraction: { state: 'off' }, embeddings: { state: 'off' } })).toBeNull()
  })

  it('is silent for a reply it cannot read', () => {
    expect(noticeFrom(undefined)).toBeNull()
    expect(noticeFrom({ extraction: ready })).toBeNull()
  })

  it('names both effects of local-only mode, each reason once, and where to look', () => {
    const blocked = { state: 'blocked', detail: 'local-only mode: no local provider' }
    expect(noticeFrom({ extraction: blocked, embeddings: blocked })).toEqual({
      headline: 'New chats are not remembered, and recall matches words only',
      detail:
        'local-only mode: no local provider. Memory settings show what each provider would receive before you allow it.',
    })
  })

  it('tells memories that wait for a vector apart from a failing recall', () => {
    const waiting = { state: 'ready', backfill_error: 'bank main: 429' }
    expect(noticeFrom({ extraction: ready, embeddings: waiting })).toEqual({
      headline: 'Some memories are recalled by words only',
      detail: 'bank main: 429',
    })
  })

  it('tells a failing embedder apart from a failing extraction', () => {
    const quota = { state: 'ready', last_error: '429 insufficient_quota' }
    expect(noticeFrom({ extraction: ready, embeddings: quota })).toEqual({
      headline: 'Recall matches words only',
      detail: '429 insufficient_quota',
    })
    expect(noticeFrom({ extraction: quota, embeddings: ready })?.headline).toBe('New chats are not remembered')
  })
})
