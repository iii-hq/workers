// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import {
  draftKey,
  draftKeysOf,
  forgetDraftsOf,
  isClosed,
  readDraft,
  reloadDraftsForTests,
  settleDraft,
  writeAnswer,
  writeDraft,
} from './answer-drafts'

const KEY = draftKey('s/1', 'q 1')
beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
  reloadDraftsForTests()
})

describe('a question’s draft', () => {
  it('outlives a reload, but not as an answer still on its way', () => {
    writeAnswer(KEY, 1, { customAnswer: 'a red one' })
    writeDraft(KEY, { index: 1, sending: true, error: 'late' })
    reloadDraftsForTests()
    expect(readDraft(KEY)).toEqual({
      index: 1,
      seed: 0,
      answers: [
        { selectedOptionValues: [], customAnswer: '', files: [] },
        { selectedOptionValues: [], customAnswer: 'a red one', files: [] },
      ],
      sending: false,
      error: null,
    })
    expect(draftKeysOf('s/1')).toEqual([KEY])
    expect(draftKeysOf('s')).toEqual([])
  })

  it('reads a broken stored copy as nothing written', () => {
    localStorage.setItem(`iii-question-answer:${KEY}`, '{"answers":[null,3]')
    expect(readDraft(KEY).answers).toEqual([])
  })

  it('gives back once what the agent never got', () => {
    writeAnswer(KEY, 0, { customAnswer: 'half a thought' })
    expect(settleDraft(KEY, undefined).text).toBe('half a thought')
    expect(settleDraft(KEY, undefined).text).toBe('')
    expect(isClosed(KEY)).toBe(true)
    reloadDraftsForTests()
    expect(draftKeysOf('s/1')).toEqual([])
  })

  it('keeps words that were sent, and gives back those another answer beat', () => {
    writeAnswer(KEY, 0, { customAnswer: ' a fig ' })
    writeAnswer(KEY, 1, {
      customAnswer: 'by the wall',
    })
    const answers = [
      { header: 'Tree', other: 'a fig' },
      { header: 'Place', choice: 'Pear' },
    ]
    expect(settleDraft(KEY, { answers, outcome: 'answered' }).text).toBe(
      'by the wall',
    )
  })

  it('gives everything back when the agent had stopped waiting', () => {
    writeAnswer(KEY, 0, { customAnswer: 'a fig' })
    const answers = [{ header: 'Tree', other: 'a fig' }]
    expect(settleDraft(KEY, { answers, outcome: 'not_delivered' }).text).toBe(
      'a fig',
    )
  })

  it('leaves another window’s words to that window once it settled them', () => {
    const name = `iii-question-answer:${KEY}`
    localStorage.setItem(
      name,
      JSON.stringify({ index: 0, answers: [{ customAnswer: 'a f' }] }),
    )
    expect(readDraft(KEY).answers[0].customAnswer).toBe('a f')
    // The other window sent "a fig" and removed its copy.
    localStorage.removeItem(name)
    expect(settleDraft(KEY, undefined).text).toBe('')
  })

  it('keeps the newest fifty, and none of a deleted chat', () => {
    vi.useFakeTimers()
    for (let n = 0; n < 60; n++) {
      vi.setSystemTime(1000 + n)
      writeAnswer(draftKey('old', `q${n}`), 0, { customAnswer: 'x' })
    }
    vi.useRealTimers()
    reloadDraftsForTests()
    const kept = draftKeysOf('old')
    expect(kept).toHaveLength(50)
    expect(kept).not.toContain(draftKey('old', 'q9'))
    expect(kept).toContain(draftKey('old', 'q10'))
    forgetDraftsOf('old')
    reloadDraftsForTests()
    expect(draftKeysOf('old')).toEqual([])
  })

  it('works without the browser’s storage', () => {
    const off = () => {
      throw new Error('denied')
    }
    vi.stubGlobal('localStorage', {
      getItem: off,
      key: off,
      removeItem: off,
      length: 3,
    })
    vi.stubGlobal('sessionStorage', undefined)
    writeAnswer(KEY, 0, { customAnswer: 'a fig' })
    expect(readDraft(KEY).answers[0].customAnswer).toBe('a fig')
    expect(settleDraft(KEY, undefined).text).toBe('a fig')
    vi.unstubAllGlobals()
  })
})
