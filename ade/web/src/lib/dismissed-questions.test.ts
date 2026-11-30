// @vitest-environment jsdom

import { afterEach, describe, expect, it } from 'vitest'
import {
  DISMISSED_QUESTIONS_KEY,
  loadDismissedQuestions,
  saveDismissedQuestions,
} from './dismissed-questions'

afterEach(() => window.localStorage.clear())

describe('dismissed questions', () => {
  it('keeps each chat’s dismissals apart, without repeats', () => {
    saveDismissedQuestions('s1', ['q1'])
    saveDismissedQuestions('s1', ['q1', 'q2'])
    saveDismissedQuestions('s2', ['q9'])
    expect(loadDismissedQuestions('s1')).toEqual(['q1', 'q2'])
    expect(loadDismissedQuestions('s2')).toEqual(['q9'])
    expect(loadDismissedQuestions('s3')).toEqual([])
  })

  it('reads a broken store as empty', () => {
    window.localStorage.setItem(DISMISSED_QUESTIONS_KEY, '[1,2]')
    expect(loadDismissedQuestions('s1')).toEqual([])
    window.localStorage.setItem(DISMISSED_QUESTIONS_KEY, '{')
    expect(loadDismissedQuestions('s1')).toEqual([])
  })
})
