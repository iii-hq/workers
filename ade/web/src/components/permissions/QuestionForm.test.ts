import { describe, expect, it } from 'vitest'
import type { AskEntry, AskQuestion } from '@/lib/backend/ask-entries'
import { answerOf, firstChoice, mayLetAgentDecide } from './QuestionForm'

const question = (over: Partial<AskQuestion> = {}): AskQuestion => ({
  header: 'Cap',
  question: 'How long?',
  multiSelect: false,
  freeText: true,
  options: [
    { label: 'One day', recommended: true },
    { label: 'One hour' },
    { label: 'Three days', recommended: true },
  ],
  ...over,
})

describe('firstChoice', () => {
  it('picks what the agent recommends, one for a single choice', () => {
    expect(firstChoice(question()).picked).toEqual(['One day'])
    expect(firstChoice(question({ multiSelect: true })).picked).toEqual([
      'One day',
      'Three days',
    ])
  })

  it('picks nothing for a card about leave to do something', () => {
    const choice = firstChoice(question(), 'security')
    expect(choice.picked).toEqual([])
    expect(answerOf(question(), choice)).toBeNull()
  })

  it('opens the field when there is nothing to choose', () => {
    const open = question({ options: [] })
    const choice = firstChoice(open)
    expect(choice.own).toBe(true)
    expect(answerOf(open, { ...choice, other: ' Two days ' })).toEqual({
      header: 'Cap',
      other: 'Two days',
    })
  })
})

describe('answerOf', () => {
  const chosen = { picked: [], own: false, other: '', skipped: false }

  it('sends the choices in the order of the card, with the person’s words', () => {
    expect(
      answerOf(question({ multiSelect: true }), {
        ...chosen,
        picked: ['Three days', 'One day', 'Not an option'],
        own: true,
        other: 'or a week',
      }),
    ).toEqual({
      header: 'Cap',
      choices: ['One day', 'Three days'],
      other: 'or a week',
    })
  })

  it('waits for the words of "Something else"', () => {
    const own = { ...chosen, picked: ['One day'], own: true, other: '  ' }
    expect(answerOf(question(), own)).toBeNull()
    expect(answerOf(question({ multiSelect: true }), own)).toBeNull()
  })

  it('says that a question was skipped', () => {
    expect(answerOf(question(), { ...chosen, skipped: true })).toEqual({
      header: 'Cap',
      skipped: true,
    })
  })
})

it('leaves no decision about leave, money or data to the agent', () => {
  const about = (kind?: string) =>
    ({ ...(kind ? { about: { class: kind } } : {}) }) as AskEntry
  expect(mayLetAgentDecide(about())).toBe(true)
  expect(mayLetAgentDecide(about('routine'))).toBe(true)
  for (const kind of ['security', 'money', 'data', 'something new'])
    expect(mayLetAgentDecide(about(kind)), kind).toBe(false)
})
