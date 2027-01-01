import { describe, expect, it } from 'vitest'
import { lookOf } from '../src/look'
import { calledBy } from '../src/names'

const names = {
  people: calledBy([
    { name: 'ana', display_name: 'Ana Souza' },
    { name: 'bia.costa', display_name: 'Bia' },
  ]),
  channels: new Set(['general']),
  emoji: new Set(['ship_day']),
}
const drawn = (text: string) =>
  lookOf(text, names)
    ?.filter((l) => l.as.length > 0)
    .map((l) => `${l.as.join('+')}:${l.text}`)

describe('the words in the field', () => {
  it('look as they will, with their marks there', () => {
    expect(drawn('a **b _c_** `d` ~~e~~')).toEqual([
      'mark:**',
      'strong:b ',
      'strong+mark:_',
      'strong+em:c',
      'strong+mark:_',
      'mark:**',
      'mark:`',
      'code:d',
      'mark:`',
      'mark:~~',
      'del:e',
      'mark:~~',
    ])
  })

  it('names only who and what there is', () => {
    expect(drawn('@ana, @nobody #general #none :ship_day: :no_such: @here')).toEqual([
      'name:@ana',
      'name:#general',
      'name::ship_day:',
      'name:@here',
    ])
  })

  it('knows a list, a quote, a heading, a link and a block of code', () => {
    expect(drawn('- one\n> two\n# three')).toEqual(['mark:- ', 'mark:> ', 'quote:two', 'mark:# ', 'strong:three'])
    expect(drawn('[docs](https://iii.dev) and https://iii.dev.')).toEqual([
      'mark:[',
      'link:docs',
      'mark:](https://iii.dev)',
      'link:https://iii.dev',
    ])
    expect(drawn('```\n**a**\n```\nb')).toEqual(['mark:```', 'code:**a**', 'mark:```'])
    // A block of code that is quoted is code, and ends where the quote does.
    expect(drawn('> ```\n> **a**\n> ```\n**b**')).toEqual([
      'mark:> ```',
      'mark:> ',
      'quote+code:**a**',
      'mark:> ```',
      'mark:**',
      'strong:b',
      'mark:**',
    ])
    expect(drawn('> ```\n> **a**\n_b_')).toEqual([
      'mark:> ```',
      'mark:> ',
      'quote+code:**a**',
      'mark:_',
      'em:b',
      'mark:_',
    ])
  })

  it('is nothing for words as any', () => {
    for (const text of ['', 'hello', 'a_b_c 2*3*4', 'one\ntwo']) expect(lookOf(text, names)).toBeNull()
  })

  it('keeps each letter where it is typed', () => {
    const texts = [
      'a **b _c_** `d',
      '@Ana Souza, @bia.costa. **@ana**',
      '```ts\nx\n\ny',
      '```\n```\n\n',
      '> > - a\n\n  1. **b**\n',
      '***a*** __b__ *c* ~d~',
      '[a](b) [c](https://d.e/f_(g)) <x@y.zz>',
      '👍 **👩‍👩‍👧** :ship_day::ship_day:',
      '\t**a**\r\n**b',
      '> ```\n>  x\n>y\n\n>',
      `${'>'.repeat(40)} **a**`,
    ]
    for (const text of texts) expect((lookOf(text, names) ?? [{ text }]).map((l) => l.text).join('')).toBe(text)
  })
})
