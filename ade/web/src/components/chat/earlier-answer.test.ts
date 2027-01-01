import { describe, expect, it } from 'vitest'
import type { AssistantMessage, Message } from '@/types/chat'
import { earlierAnswers } from './earlier-answer'

const say = (id: string, content = id): AssistantMessage => ({
  id,
  role: 'assistant',
  content,
  stopReason: 'function_call',
  createdAt: 0,
})
const call = (functionId = 'garden::water'): Message => ({
  id: functionId,
  role: 'function-call',
  functionId,
  input: {},
  output: {},
  createdAt: 0,
})
const long = (length: number) => say('answer', 'x'.repeat(length))
const watch = call('github::pr::watch')

describe('earlierAnswers', () => {
  const done = say('done', 'Done')
  /** What is found above the closing words, after a call. */
  const found = (between: Message[], closing: Message = done) =>
    earlierAnswers([call(), ...between, closing], between.length + 1).map(
      ({ id }) => id,
    )
  const table = say('answer', '| a | b |\n| - | - |\n| 1 | 2 |')
  const note = (length: number) => say('note', 'y'.repeat(length))

  it.each<[string, Message[], Message?]>([
    ['one call', [long(300), call()]],
    ['two calls', [long(300), call(), call()]],
    ['many calls', [long(1000), ...Array(9).fill(call())]],
    ['closing words with a list', [long(1000), call()], say('x', '- a\n- b')],
    ['calls that only tidy up', [long(200), ...Array(6).fill(watch)]],
    ['a small note', [table, call(), note(100), call()]],
    ['a longer note', [long(900), call(), note(420), call(), call()]],
    [
      'two calls, as code',
      [say('answer', 'So:\n```ts\nrun()\n```'), call(), call()],
    ],
    [
      'two calls, as a short list',
      [
        say('answer', '1. Bug in the list\n2. Slow start\n3. Typo'),
        call(),
        call(),
      ],
      say('x', 'I labelled them.'),
    ],
  ])('finds the answer above %s', (_, between, closing) => {
    expect(found(between, closing)).toEqual(['answer'])
  })

  it.each<[string, Message[], Message?]>([
    ['a short note', [say('Looking around.'), call()]],
    [
      'a long progress note',
      [
        say('note', `I'm checking which are fixed. ${'x '.repeat(300)}`),
        call(),
      ],
    ],
    // They say it all once more.
    ['closing words as long', [long(300), call()], say('x', 'z'.repeat(250))],
  ])('finds none that is %s', (_, between, closing) => {
    expect(found(between, closing)).toEqual([])
  })

  it('takes the last table and the longest reply, and one that is both once', () => {
    const small = say('small', '| x |\n| - |\n| 1 |')
    expect(found([small, table, call(), note(2000), call()])).toEqual([
      'answer',
      'note',
    ])
    expect(found([note(2000), call(), table, call()])).toEqual([
      'note',
      'answer',
    ])
    const both = say('both', `${table.content}\n\n${'x'.repeat(500)}`)
    expect(found([note(200), call(), both, call()])).toEqual(['both'])
    // The closing words say the longer one once more, and the table not.
    const again = say('again', 'z'.repeat(2000))
    expect(found([table, call(), note(2000), call()], again)).toEqual([
      'answer',
    ])
  })

  it('takes "Let me be clear" for an answer', () => {
    const clear = say('answer', `Let me be clear: ${'x '.repeat(100)}`)
    expect(found([clear, call()])).toEqual(['answer'])
  })

  it('takes the last of two as long', () => {
    expect(found([note(500), call(), long(500)])).toEqual(['answer'])
  })
})
