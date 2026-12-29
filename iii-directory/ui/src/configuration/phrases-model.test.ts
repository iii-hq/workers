import { expect, it } from 'vitest'
import cases from '../../../tests/fixtures/skill_phrases.json'
import { phraseRows, phrasesIn, problemsIn, savedPhrases, withPhrases } from './phrases-model'

it('reads what is in a field', () => {
  expect(phrasesIn(' babysit,  keep an  eye on,, babysit ')).toEqual(['babysit', 'keep an eye on'])
  expect(phrasesIn(' , ')).toEqual([])
})

// Prevents: a phrase taken here that the worker leaves out. Its tests read the same file.
it('names what is no phrase, and the rule it breaks', () => {
  expect(problemsIn(cases.phrases)).toEqual([])
  expect(cases.refused.length).toBeGreaterThan(0)
  for (const [phrase, problem] of cases.refused) {
    expect(problemsIn([phrase, 'watch'])).toEqual([`“${phrase}” ${problem}`])
  }
  const many = Array.from({ length: 21 }, (_, n) => `phrase ${n}`)
  expect(problemsIn(many)).toEqual(['A skill can have 20 phrases at most'])
  expect(problemsIn(many.slice(1))).toEqual([])
  // A setting that was written elsewhere isn't on one line yet.
  expect(problemsIn(['c++ ', 'a  b  c  d  e', ''])).toHaveLength(2)
  expect(problemsIn([...many.slice(1), 'Phrase 1'])).toEqual([])
})

it('keeps the other skills, and drops the setting once nothing is left', () => {
  const saved = { a: ['x y'], b: [] }
  expect(withPhrases(saved, 'a', null)).toEqual({ b: [] })
  expect(withPhrases(saved, 'b', ['watch'])).toEqual({ a: ['x y'], b: ['watch'] })
  expect(withPhrases({ a: ['x y'] }, 'a', null)).toBeUndefined()
  expect(savedPhrases({ a: ['x', 7], b: 'x' })).toEqual({ a: ['x'] })
  expect(savedPhrases(null)).toEqual({})
})

it('shows skills with phrases, those that are off, and one just added', () => {
  const skills = [
    { id: 'quiet', title: 'Quiet' },
    { id: 'kit/pr', title: 'Babysit PR', phrases: ['babysit'], phrases_by: 'skill' as const },
    { id: 'mine', title: 'Mine', phrases: ['watch'], phrases_by: 'person' as const },
    { id: 'new', title: 'New' },
  ]
  const rows = phraseRows(skills, { mine: ['watch'], gone: [] }, ['new'])
  expect(rows).toEqual([
    { id: 'kit/pr', title: 'Babysit PR', own: null, inFile: ['babysit'] },
    { id: 'gone', title: 'gone', own: [], inFile: [] },
    { id: 'mine', title: 'Mine', own: ['watch'], inFile: [] },
    { id: 'new', title: 'New', own: null, inFile: [] },
  ])
})
