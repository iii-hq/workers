import { describe, expect, it } from 'vitest'
import { lastWords, shortNames, shortTitle, whoWrote } from '../src/short'

const person = (name: string, display_name: string) => ({ name, display_name })
const ana = person('ana-s', 'Ana Souza')
const bia = person('bia.s', 'Bia Ramos')
const caio = person('caiol', 'Caio Lima')
const dani = person('dani-dev', 'Dani Rocha')
const eva = person('eva', 'Eva Luz')
const team = [ana, bia, caio, dani, eva]

describe('what people are called where there is little room', () => {
  it('by their first name, and by all of it when another has the same', () => {
    expect([...shortNames([ana, bia, person('ana-p', 'Ana Prado')]).values()]).toEqual([
      'Ana Souza',
      'Bia',
      'Ana Prado',
    ])
  })
  it('a conversation of several is called after the others, and any other as it is', () => {
    expect(shortTitle({ kind: 'direct', title: 'Bia Ramos, Caio Lima', people: [ana, bia, caio] }, 'ana-s', team)).toBe(
      'Bia, Caio',
    )
    expect(shortTitle({ kind: 'direct', title: 'Bia Ramos', people: [ana, bia] }, 'ana-s', team)).toBe('Bia Ramos')
    expect(shortTitle({ kind: 'private', title: 'board', people: [ana, bia, caio] }, 'ana-s', team)).toBe('board')
  })
})

describe('the last words under a name', () => {
  const last = (from: typeof ana, text: string, mine = false) => ({ person: from, mine, text })
  it('say who wrote them, but not between two', () => {
    expect(lastWords(last(caio, '@ana-s **0.9.3**, the one from this morning.'), false, team)).toBe(
      'Caio: @Ana 0.9.3, the one from this morning.',
    )
    expect(lastWords(last(bia, 'See you at three'), true, team)).toBe('See you at three')
    expect(lastWords(last(ana, 'See you at three', true), true, team)).toBe('You: See you at three')
  })
})

describe('who wrote in a thread', () => {
  const from = (...people: (typeof ana)[]) => people.map((p) => ({ person: p }))
  it('each once, as they came', () => {
    expect(whoWrote(from(ana, caio, dani, caio, bia), team)).toBe('Ana, Caio, Dani and Bia')
    expect(whoWrote(from(ana, ana), team)).toBe('Ana')
    expect(whoWrote([], team)).toBe('')
  })
  it('of more than four the rest are counted, and an app has its own name', () => {
    expect(whoWrote(from(...team), team)).toBe('Ana, Bia, Caio and 2 others')
    expect(whoWrote([{ person: ana, app: { name: 'Release notes' } }, ...from(bia)], team)).toBe(
      'Release notes and Bia',
    )
  })
})
