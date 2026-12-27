import { describe, expect, it } from 'vitest'
import { splitComposerTokens } from './tokens'

const chips = (text: string, typing = false) =>
  splitComposerTokens(text, { typing })
    .filter((segment) => segment.type !== 'text')
    .map((segment) => [segment.type, 'source' in segment && segment.source])

describe('splitComposerTokens', () => {
  it('finds each kind of token and keeps its source', () => {
    expect(
      chips(
        'Use @fn(engine::echo) on #file(src/a b.ts:3-9) with /skill:coder/index for @kanban(id="AB-12").',
      ),
    ).toEqual([
      ['function', '@fn(engine::echo)'],
      ['file', '#file(src/a b.ts:3-9)'],
      ['skill', '/skill:coder/index'],
      ['mention', '@kanban(id="AB-12")'],
    ])
  })

  it.each([
    'either/skill:x',
    'me@kanban(id="1")',
    '@fn(has space)',
    '`@fn(a::b)` and ``#file(a.ts)``',
    '@file(id="x")',
    '#file( )',
  ])('leaves %j as text', (text) => {
    expect(chips(text)).toEqual([])
  })

  it('reads what stands beside code by itself', () => {
    expect(chips('`x` @fn(a::b) `@fn(c::d)` @fn(e::f)')).toEqual([
      ['function', '@fn(a::b)'],
      ['function', '@fn(e::f)'],
    ])
    expect(chips('type `#file(` to add #file(b.ts)')).toEqual([
      ['file', '#file(b.ts)'],
    ])
    expect(chips('`code`/skill:coder/index')).toEqual([
      ['skill', '/skill:coder/index'],
    ])
  })

  it('never reads a token across lines', () => {
    expect(chips('#file(\n- one\n- two)')).toEqual([])
    expect(chips('#file(\n@fn(a::b)')).toEqual([['function', '@fn(a::b)']])
  })

  it('waits for a space after a skill while it is being typed', () => {
    expect(chips('/skill:r\nnext line', true)).toEqual([])
    expect(chips('/skill:rev', true)).toEqual([])
    expect(chips('/skill:review now', true)).toEqual([
      ['skill', '/skill:review'],
    ])
    expect(chips('/skill:review')).toEqual([['skill', '/skill:review']])
  })

  it('joins back to the same text', () => {
    const text =
      '@fn(a::b)@fn(c::d) `code #file(x)` #file(y) /skill:z\n/skill:z'
    expect(
      splitComposerTokens(text)
        .map((s) => (s.type === 'text' ? s.text : s.source))
        .join(''),
    ).toBe(text)
  })
})
