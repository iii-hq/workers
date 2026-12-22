/** What a chat would be told (M11 C). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { spans } from '../src/model/match'
import { marked } from '../src/model/told'
import { record, SHOP, SITE, YOU } from './data'
import { app, called, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function ask(params: object = {}, w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('ask', { bank: SHOP, ...params } as never)
  await host.tick(10)
}
async function question(text: string) {
  await host.type('question', text)
  await host.tick(400)
}

describe('what it would be told', () => {
  it('before a question: what goes in every chat', async () => {
    await ask()
    expect(host.prop('ask-page', 'subtitle')).toBe('As a new chat in acme/shop')
    expect(called(host, 'memory::preview')).toEqual([{ query: '', bank: SHOP, explain: true }])
    expect(read(host, 'head')).toEqual(['Every chat is told 1 memory'])
    expect(read(host, 'always')).toEqual([
      'IN EVERY CHAT',
      'Whatever you ask',
      'Ana wants small pull requests, one idea each.',
      expect.stringContaining('Never use em-dashes.'),
      expect.stringContaining('Never bump a version by hand'),
    ])
  })

  it('the lines the question brings, in order, its words strong, and the close ones with why not', async () => {
    await ask()
    await question('Why did the stock sync fail?')
    expect(read(host, 'head')).toEqual(['It will be told 3 memories'])
    expect(read(host, `line:${SHOP}/s2`)).toEqual([
      '1',
      'The **stock** **sync** runs every 15 minutes and gives up after 30 seconds.',
      'acme/shop · Said twice, last today',
    ])
    expect(read(host, 'close').slice(0, 3)).toEqual([
      'CLOSE, BUT NOT TOLD',
      'A returned item counts as **stock** only after the warehouse checks it.',
      'acme/shop · Only “stock” in common, and it takes two words',
    ])
  })

  it('a close one can go in every chat', async () => {
    await ask({ question: 'Why did the stock sync fail?' })
    await host.press(`line:${SHOP}/s20`)
    await host.press(`always:${SHOP}/s20`)
    expect(called(host, 'memory::update')).toEqual([
      { bank: SHOP, id: 's20', expected_memory: { revision: 1 }, pinned: true },
    ])
    expect(host.toasts[0]).toMatchObject({ text: 'Every chat is told it from now on.' })
    // What is told follows it.
    await host.tick(400)
    expect(read(host, 'always')).toContain('A returned item counts as stock only after the warehouse checks it.')
  })

  it('from the book about you, the repository it heard of last', async () => {
    await ask({ bank: YOU })
    expect(host.prop('ask-page', 'subtitle')).toBe('As a new chat in acme/shop')
  })

  it('asked from elsewhere, other memories', async () => {
    await ask({ question: 'Where are the product photos?' })
    await host.press(`from:${SITE}`)
    await host.tick(400)
    expect(host.prop('ask-page', 'subtitle')).toBe('As a new chat in acme/site')
    expect(shown(host, `line:${SITE}/t2`)).toBe(true)
    await host.press(`from:${YOU}`)
    await host.tick(400)
    expect(host.prop('ask-page', 'subtitle')).toBe('As a new chat without a repository')
    expect(host.prop('nothing', 'visible')).not.toBe(false)
  })

  it('one that came by its meaning says so', async () => {
    await ask({}, world({ preview: { memories: [{ memory: record('s5'), bank: SHOP, by: [] }] } }))
    expect(read(host, `line:${SHOP}/s5`)).toContain('acme/shop · close in meaning')
  })

  it('says what was cut, and copies the text word for word', async () => {
    await ask({}, world({ preview: { rules_truncated: true, pinned_skipped: ['a', 'b'] } }))
    expect(read(host, 'fits')).toEqual(['The rules were too long, and were cut. 2 pinned memories had no room.'])
    await host.press('copy')
    expect(host.clipboard[0]).toMatch(/^## Memory[\s\S]*<memory>\n- Ana wants small pull requests/)
  })

  it('a question that rests is kept for next time', async () => {
    await ask({ question: 'Who owns billing invoices?' })
    await host.tick(5000)
    expect(host.storage.get('questions')).toEqual(['Who owns billing invoices?'])
    await host.press('tried:Who owns billing invoices?')
    expect(shown(host, `line:${SHOP}/s5`)).toBe(true)
  })

  it('says when it could not be tried, and nothing false', async () => {
    await ask({}, world({ broken: { 'memory::preview': new HostError('timeout', 'x') } }))
    expect(read(host, 'ask-error')).toEqual(['Couldn’t try it: The memory worker took too long to answer.'])
    expect(shown(host, 'head')).toBe(false)
  })
})

describe('words in Markdown', () => {
  const is = (text: string) => ['stock', 'api'].flatMap((word) => spans(text.toLowerCase(), word))
  it('keeps the text as it was written', async () => {
    host = await app(world())
    expect(marked('Stock of *bold* api_key [x](y)', is)).toBe('**Stock** of \\*bold\\* **api**\\_key \\[x\\](y)')
    expect(marked('1. not a list', is)).toBe('1\\. not a list')
    expect(marked('# api', is)).toBe('\\# **api**')
  })
})
