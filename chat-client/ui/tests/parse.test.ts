import { describe, expect, it } from 'vitest'
import { calledBy } from '../src/names'
import { inline, onlyEmoji, parse } from '../src/parse'
import { plain } from '../src/plain'

const names = {
  people: calledBy([
    { name: 'ana', display_name: 'Ana Souza' },
    { name: 'anas', display_name: 'Ana Souza Lima' },
    { name: 'bia.costa', display_name: 'Bia' },
    { name: 'caio', display_name: 'Caio de Sá' },
  ]),
  channels: new Set(['general']),
  emoji: new Set(['ship_day', '100']),
}
const kinds = (text: string) => inline(text, names).map((p) => ('text' in p ? `${p.is}:${p.text}` : p.is))

describe('what people write', () => {
  it('a line of a thousand marks is not a thousand quotes', () => {
    expect(JSON.stringify(parse('>'.repeat(5000), names)).split('"quote"')).toHaveLength(7)
    expect(plain(`> yes\niii://chat/0b5c-1 then`)).toBe('yes a message then')
    expect(kinds('see iii://chat/0b5c-1.')).toEqual(['text:see ', 'link', 'text:.'])
  })
  it('keeps lines as lines', () => {
    expect(kinds('one\ntwo')).toEqual(['text:one', 'break', 'text:two'])
  })
  it('reads the marks and leaves arithmetic and names alone', () => {
    expect(kinds('**now** `a*b*c` 2*3*4 snake_case_name _yes_')).toEqual([
      'strong',
      'text: ',
      'code:a*b*c',
      'text: 2*3*4 snake_case_name ',
      'em',
    ])
  })
  it('links addresses without the end of the sentence', () => {
    const [, link, rest] = inline('(see https://a.dev/x_(y)).', names)
    expect(link).toMatchObject({ is: 'link', href: 'https://a.dev/x_(y)' })
    expect(rest).toMatchObject({ is: 'text', text: ').' })
  })
  it('never makes a link of anything but web and mail addresses', () => {
    expect(kinds('[x](javascript:alert(1)) [y](data:text/html,1)').every((k) => k.startsWith('text:'))).toBe(true)
  })
  it('shows a linked picture as a link, never as a picture', () => {
    expect(inline('![cat](https://a.dev/cat.png)', names)).toEqual([
      { is: 'link', href: 'https://a.dev/cat.png', children: [{ is: 'text', text: 'cat' }] },
    ])
  })
  it('knows people and channels, not every @ and #', () => {
    expect(kinds('@ana, @Bia.Costa. @nobody a@ana.dev #general #42')).toEqual([
      'person:@ana',
      'text:, ',
      'person:@Bia.Costa',
      'text:. @nobody ',
      'link',
      'text: ',
      'channel:#general',
      'text: #42',
    ])
    expect(kinds('@channel look')).toEqual(['everyone:@channel', 'text: look'])
  })
  it('knows a person whose name is typed in full, the longest that fits', () => {
    expect(kinds('@Ana Souza, @ana souza! @Ana Souza Lima and @Caio de Sá.')).toEqual([
      'person:@Ana Souza',
      'text:, ',
      'person:@ana souza',
      'text:! ',
      'person:@Ana Souza Lima',
      'text: and ',
      'person:@Caio de Sá',
      'text:.',
    ])
    const [first] = inline('@Ana Souza Lima', names)
    expect(first).toMatchObject({ name: 'anas' })
    // Somebody else, and only the name.
    expect(kinds('@Ana Souzada')).toEqual(['text:@Ana Souzada'])
    expect(kinds('@ana Silva')).toEqual(['person:@ana', 'text: Silva'])
    expect(kinds('**@Ana Souza** `@ana`')).toEqual(['strong', 'text: ', 'code:@ana'])
  })
  it('strikes out with one wave as with two', () => {
    const [del] = inline('~at ten~', names)
    expect(del).toEqual({ is: 'del', children: [{ is: 'text', text: 'at ten' }] })
    expect(kinds('~~a~~ ~b~, ~5 to ~6 ~/a and ~/b a~b~c')).toEqual([
      'del',
      'text: ',
      'del',
      'text:, ~5 to ~6 ~/a and ~/b a~b~c',
    ])
    expect(plain('~old~ ~~older~~ ~5 to ~6')).toBe('old older ~5 to ~6')
  })
  it('reads code, quotes, lists and tables as blocks', () => {
    const blocks = parse(
      'hi\n```ts\nlet a = 1\n\n# no\n```\n> said\n> **x**\n1. a\n2. b\n- c\n  - d\n| a | b |\n| 1 | 2 |',
      names,
    )
    expect(blocks.map((b) => b.is)).toEqual(['text', 'code', 'quote', 'list', 'list', 'code'])
    expect(blocks[1]).toMatchObject({ language: 'ts', text: 'let a = 1\n\n# no' })
    expect(blocks[4]).toMatchObject({ items: [{ depth: 0 }, { depth: 1 }] })
  })
  it('keeps an open code fence as code', () => {
    expect(parse('```\nstill typing', names)).toEqual([{ is: 'code', language: '', text: 'still typing' }])
  })
  it('says a message in one line', () => {
    expect(plain('**Hi** [there](https://a.dev)\n- `x`\n> y')).toBe('Hi there x y')
    // What a message that was passed on quotes is a quote in a quote.
    expect(plain('Look\n\n> > yes\n> > - no\n>\n> then')).toBe('Look yes no then')
    expect(plain('the *second* one, _not_ 2*3*4 nor a_name_of')).toBe('the second one, not 2*3*4 nor a_name_of')
  })
  it('stays fast on a hostile text', () => {
    const start = performance.now()
    for (const text of [
      '*'.repeat(20_000),
      '['.repeat(20_000),
      '`'.repeat(20_000),
      '_a'.repeat(10_000),
      '**a '.repeat(5_000),
      '@'.repeat(20_000),
      '@ana souz'.repeat(2_000),
      '~a '.repeat(7_000),
    ]) {
      parse(text, names)
      onlyEmoji(text)
      plain(text)
    }
    expect(performance.now() - start).toBeLessThan(1_500)
  })
  it('knows a message of only emoji', () => {
    expect(onlyEmoji('🎉')).toBe(true)
    expect(onlyEmoji('👍🏽 ❤️')).toBe(true)
    expect(onlyEmoji('🇧🇷')).toBe(true)
    expect(onlyEmoji('3')).toBe(false)
    expect(onlyEmoji('ok 👍')).toBe(false)
  })

  it("shows the team's emoji where they are named, and the name of one that was taken away", () => {
    expect(kinds('all :ship_day::ship_day: go :gone: 10:100:5 `:ship_day:`')).toEqual([
      'text:all ',
      'emoji::ship_day:',
      'emoji::ship_day:',
      'text: go :gone: 10:100:5 ',
      'code::ship_day:',
    ])
    expect(kinds('**:ship_day:**, https://a.dev/:100:/a')).toEqual(['strong', 'text:, ', 'link'])
    expect([':ship_day:', ':ship_day: 🎉', ':gone:', 'a :ship_day:'].map((t) => onlyEmoji(t, names.emoji))).toEqual([
      true,
      true,
      false,
      false,
    ])
  })
})
