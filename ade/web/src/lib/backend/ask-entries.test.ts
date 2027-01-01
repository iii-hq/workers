import { describe, expect, it } from 'vitest'
import { parseAskEntry } from './ask-entries'

const card = (permission: object, options = ['Allow once', 'Deny']) => ({
  session_id: 's',
  question_id: 'q',
  state: 'open',
  questions: [
    {
      header: 'Permission',
      question: 'May Claude Code run npm test?',
      options: options.map((label) => ({ label })),
    },
  ],
  permission: {
    plain: 'Run npm test',
    choices: [
      { label: 'Allow once', kind: 'allow_once' },
      { label: 'Deny', kind: 'deny' },
    ],
    ...permission,
  },
})

describe('parseAskEntry', () => {
  it('reads a permission whose buttons are the labels of its question', () => {
    expect(parseAskEntry(card({}))?.permission?.plain).toBe('Run npm test')
  })

  // Each of these would put a button on screen that sends something the
  // harness did not offer, or hide an answer it did: the plain question is
  // drawn instead, with every label of the card on it.
  it.each([
    [
      'a label the question does not have',
      {
        choices: [
          { label: 'Allow once', kind: 'allow_once' },
          { label: 'No', kind: 'deny' },
        ],
      },
      undefined,
    ],
    [
      'a kind nobody knows',
      {
        choices: [
          { label: 'Allow once', kind: 'allow_forever' },
          { label: 'Deny', kind: 'deny' },
        ],
      },
      undefined,
    ],
    [
      'no way to deny',
      { choices: [{ label: 'Allow once', kind: 'allow_once' }] },
      ['Allow once'],
    ],
    ['an option with no kind', {}, ['Allow once', 'Deny', 'Allow for a day']],
  ])('falls back to the question with %s', (_, permission, options) => {
    const entry = parseAskEntry(card(permission, options))
    expect(entry?.questions).toHaveLength(1)
    expect(entry?.permission).toBeUndefined()
  })

  it('reads no card with a question that has no answer', () => {
    expect(
      parseAskEntry({
        ...card({}),
        questions: [{ header: 'A', question: 'B?', free_text: false }],
      }),
    ).toBeNull()
    expect(parseAskEntry({ ...card({}), state: 'melted' })).toBeNull()
  })
})
