import { describe, expect, it } from 'vitest'
import type { PersonRef, Question } from '../src/api'
import { asked, changed, choicesIn, figureOf, hueOfOption, ready, settled, standing, withOption } from '../src/ask'

const read = (text: string, names: string[] = []) => {
  const found = choicesIn(text, names)
  return found && [found.question, ...found.options]
}

describe('the choices in a sentence', () => {
  it('are read out of a question that names them', () => {
    expect(read('When do we record the demo, Thu 15:00, Fri 10:00 or Mon 11:00?')).toEqual([
      'When do we record the demo?',
      'Thu 15:00',
      'Fri 10:00',
      'Mon 11:00',
    ])
    expect(read('Thursday, Friday or Monday?')).toEqual(['Thursday, Friday or Monday?', 'Thursday', 'Friday', 'Monday'])
    expect(read('Which one: red, green, or blue?')).toEqual(['Which one?', 'Red', 'Green', 'Blue'])
    expect(read('When do we meet? Thursday or Friday?')).toEqual(['When do we meet?', 'Thursday', 'Friday'])
    expect(read('Do we ship 0.9.3 or 0.9.4?')).toEqual(['Do we ship 0.9.3 or 0.9.4?', '0.9.3', '0.9.4'])
    expect(read('It is ready. Shall we have the red or the blue one first?')).toEqual([
      'Shall we have the red or the blue one first?',
      'Red',
      'Blue one',
    ])
  })

  it('are read in Portuguese, too', () => {
    expect(read('Quando gravamos a demo, quinta às 15h, sexta às 10h ou segunda às 11h?')).toEqual([
      'Quando gravamos a demo?',
      'Quinta às 15h',
      'Sexta às 10h',
      'Segunda às 11h',
    ])
    expect(read('Vocês preferem azul ou verde?')).toEqual(['Vocês preferem azul ou verde?', 'Azul', 'Verde'])
    expect(read('Vamos sexta ou segunda?')).toEqual(['Vamos sexta ou segunda?', 'Sexta', 'Segunda'])
  })

  it('leave out who is asked', () => {
    const names = ['bia', 'Dani Rocha']
    expect(read('@bia @Dani Rocha when do we meet, Thursday or Friday?', names)).toEqual([
      'When do we meet?',
      'Thursday',
      'Friday',
    ])
  })

  it('are not seen where nothing is chosen', () => {
    for (const text of [
      '',
      'Do we ship on Friday?',
      'It runs on Mac, Windows or Linux.',
      'Did you read what I wrote about the prices of the old plans yesterday evening, or do you want me to tell you?',
      'a, b, c, d, e or f?',
      'yes or yes?',
      'or?',
      `${'x, '.repeat(2000)} or y?`,
    ])
      expect(read(text), text.slice(0, 60)).toBeNull()
  })

  it('take no long time to be looked for', () => {
    const began = performance.now()
    for (const text of ['a or '.repeat(2400), `${', '.repeat(6000)}or?`, `${' '.repeat(12000)}?`, '@'.repeat(12000)])
      choicesIn(text, ['bia'])
    expect(performance.now() - began).toBeLessThan(300)
  })
})

describe('a question that is made', () => {
  const made = asked('red, green or blue')

  it('begins with what the words say, or with yes and no', () => {
    expect(made).toEqual({
      question: 'Red, green or blue?',
      options: ['Red', 'Green', 'Blue'],
      several: false,
      count: false,
    })
    expect(asked('do we ship on Friday?')).toMatchObject({ question: 'Do we ship on Friday?', options: ['Yes', 'No'] })
    expect(asked('how many mugs, red or blue?').count).toBe(true)
  })

  it('changes as one says', () => {
    expect(changed(made, 'add pink').options).toEqual(['Red', 'Green', 'Blue', 'Pink'])
    expect(changed(made, 'without green').options).toEqual(['Red', 'Blue'])
    expect(changed(made, 'sem o que não existe')).toBe(made)
    expect(changed(made, 'White').options).toContain('White')
    expect(changed(made, 'ask how many').count).toBe(true)
    expect(changed(made, 'several each').several).toBe(true)
    expect(changed(made, 'which of these goes first?').question).toBe('Which of these goes first?')
    expect(withOption(made, ' red ')).toBe(made)
  })

  it('goes with two to five that differ', () => {
    expect(ready(made)).toBe(true)
    expect(ready({ ...made, question: ' ' })).toBe(false)
    expect(ready({ ...made, options: ['Red'] })).toBe(false)
    expect(ready({ ...made, options: ['Red', ' red'] })).toBe(false)
    expect(ready({ ...made, options: ['Red', ''] })).toBe(false)
  })
})

describe('an option', () => {
  it('shows its number, and its own colour when it is one', () => {
    expect(['Thu 15:00', '14:30', '0.9.3', '15h', 'Yes', 'Ticket 1234567'].map(figureOf)).toEqual([
      '15',
      '14:30',
      '0.9.3',
      '15',
      null,
      null,
    ])
    expect(hueOfOption('Verde', 0)).toBe('green')
    expect(hueOfOption('Thu', 0)).toBe('orange')
  })
})

describe('the line under a question', () => {
  const person = (name: string): PersonRef => ({ name, display_name: name })
  const question = (more: Partial<Question>): Question => ({
    question: 'Which?',
    several: false,
    count: false,
    options: [
      { text: 'Red', mine: false, my_number: null, people: [], total: 24 },
      { text: 'Blue', mine: false, my_number: null, people: [], total: 6 },
    ],
    waiting: [],
    asked: 0,
    answered: 0,
    ...more,
  })
  const line = (more: Partial<Question>) => standing(question(more), (p) => p.name)

  it('says for whom it waits, and how it stands', () => {
    expect(line({})).toBe('Nobody answered yet')
    expect(line({ asked: 3, answered: 1, waiting: ['Bia', 'Dani'].map(person) })).toBe('Waiting for Bia and Dani')
    expect(line({ asked: 9, answered: 1, waiting: 'abcd'.split('').map(person) })).toBe('Waiting for 4 people')
    expect(line({ answered: 1 })).toBe('1 person answered')
    expect(line({ asked: 2, answered: 2 })).toBe('Everybody answered')
    expect(line({ count: true, answered: 2 })).toBe('Red goes first, 24 of them')
    expect(settled(question({ asked: 2, answered: 2 }))).toBe(true)
    expect(settled(question({ answered: 2 }))).toBe(false)
  })
})
