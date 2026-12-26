/** What a chat would be told (M11 C). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { spans } from '../src/model/match'
import { marked } from '../src/model/told'
import { type Json, record, SHOP, SITE, YOU } from './data'
import { answersOf, app, called, read, ready, shown, type World, world } from './fake'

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
    expect(called(host, 'memory::preview')).toEqual([{ query: '', bank: SHOP, explain: true, by_words: true }])
    expect(read(host, 'head')).toEqual(['Every chat is told 1 memory'])
    expect(read(host, 'fits')).toEqual(['Everything fits. Nothing was cut.'])
    expect(read(host, 'always')).toEqual([
      'IN EVERY CHAT',
      'Whatever you ask',
      'Ana wants small pull requests, one idea each.',
      expect.stringContaining('Never use em-dashes.'),
      expect.stringContaining('Never bump a version by hand'),
    ])
  })

  it('memories that are off are said to be, with a question and before one', async () => {
    const w = world()
    w.preview = { retrieval: 'none', injects_memories: false, memories: [], left_out: [] }
    await ask({}, w)
    const off = 'Memories are off here: a chat is told only the rules.'
    expect(read(host, 'fits')).toEqual([off])
    expect(read(host, 'nothing')[0]).toBe('Memories are off here, so no question brings one.')
    await question('Why did the stock sync fail?')
    expect(read(host, 'fits')).toEqual([off])
    expect(read(host, 'nothing')[0]).toBe('Memories are off here, so no question brings one.')
  })

  it('a worker that does not say whether they are off: nor does the page', async () => {
    const w = world()
    w.preview = { retrieval: 'none', injects_memories: undefined }
    await ask({}, w)
    expect(read(host, 'fits')).toEqual(['Everything fits. Nothing was cut.'])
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

  it('each line has its own words strong, and its own reason', async () => {
    const [first, second] = [record('s2'), record('s20')]
    const told = [
      { memory: first, bank: SHOP, by: [{ word: 'stock' }] },
      { memory: second, bank: SHOP, by: [{ word: 'item' }] },
    ]
    await ask({}, world({ preview: { memories: told } }))
    expect(read(host, `line:${SHOP}/s2`)[1]).toContain('**stock**')
    expect(read(host, `line:${SHOP}/s20`)[1]).toContain('**item**')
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
    await host.tick(600)
    expect(read(host, 'always')).toContain('A returned item counts as stock only after the warehouse checks it.')
  })

  it('from the book about you, the repository it heard of last', async () => {
    await ask({ bank: YOU })
    expect(host.prop('ask-page', 'subtitle')).toBe('As a new chat in acme/shop')
  })

  it('asked from elsewhere, other memories', async () => {
    await ask({ question: 'Where are the product photos?' })
    await host.press(`from:${SITE}`)
    await host.tick(600)
    expect(host.prop('ask-page', 'subtitle')).toBe('As a new chat in acme/site')
    expect(shown(host, `line:${SITE}/t2`)).toBe(true)
    await host.press(`from:${YOU}`)
    await host.tick(600)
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

describe('where a question goes', () => {
  const asks = () => called(host, 'memory::preview').map((p) => [p.query, p.by_words])
  const HERE = { model: 'sentence-transformers/all-MiniLM-L6-v2@e4ce9877', provider: 'minilm', here: true }

  const at = (embedding: Json) => {
    const w = world({ embedding })
    w.goes.meaning[0] = ready('minilm', 'minilm', 'local')
    return w
  }

  it('as it is typed, nowhere: by its words alone; Enter asks by meaning, and says who reads it', async () => {
    await ask()
    await question('Why did the')
    await question('Why did the stock sync fail?')
    expect(asks()).toEqual([
      ['', true],
      ['Why did the', true],
      ['Why did the stock sync fail?', true],
    ])
    expect(read(host, 'how')).toEqual([
      'By words, as you type. By meaning, it goes to text-embedding-3-small at OpenAI.',
      'By meaning',
    ])
    await host.submit('question')
    await host.tick(10)
    expect(asks().slice(3)).toEqual([['Why did the stock sync fail?', false]])
    expect(read(host, 'how')).toEqual(['By words and by meaning, through text-embedding-3-small at OpenAI.'])
    // Another question is another one: nobody asked for it by meaning.
    await question('Why did the stock sync fail twice?')
    expect(asks().at(-1)).toEqual(['Why did the stock sync fail twice?', true])
    await host.press('by-meaning')
    await host.tick(10)
    expect(asks().at(-1)).toEqual(['Why did the stock sync fail twice?', false])
  })

  it('a model of this engine: it says that instead', async () => {
    await ask({ question: 'Who owns billing invoices?' }, at(HERE))
    expect(read(host, 'how')[0]).toBe('By words, as you type. By meaning, all-MiniLM-L6-v2 compares it on this engine.')
    await host.press('by-meaning')
    await host.tick(10)
    expect(read(host, 'how')).toEqual(['By words and by meaning, with all-MiniLM-L6-v2 on this engine.'])
  })

  it('no model: by its words, with nothing to press', async () => {
    await ask({ question: 'Who owns billing invoices?' }, world({ semantic: false }))
    expect(read(host, 'how')).toEqual([])
    await host.submit('question')
    await host.tick(500)
    expect(asks().every(([, by_words]) => by_words === true)).toBe(true)
  })

  it('a model that does not answer: what is here came by words, and it can be asked again', async () => {
    const w = world()
    await ask({ question: 'Who owns billing invoices?' }, w)
    w.preview = { retrieval: 'bm25-entity' }
    await host.press('by-meaning')
    await host.tick(10)
    expect(read(host, 'how')).toEqual([
      'text-embedding-3-small did not answer, so this is by words alone.',
      'Try again',
    ])
    w.preview = {}
    await host.press('by-meaning')
    await host.tick(10)
    expect(read(host, 'how')[0]).toMatch(/^By words and by meaning/)
  })

  it('found by words alone, nothing says it does not mean the same', async () => {
    await ask({ question: 'helicopter pads' })
    expect(read(host, 'nothing')[0]).toBe(
      'No memory shares two words with this. By meaning, one that says it in others may still come up.',
    )
    await host.press('by-meaning')
    await host.tick(10)
    expect(read(host, 'nothing')[0]).toMatch(/or means the same, so/)
  })

  it('an older worker, that always asks the model: only Enter sends it', async () => {
    const w = world()
    await ask({}, w, {
      calls: {
        'memory::bank::list': (p: Json, h: TestHost) => {
          const { embedding: _, ...answer } = answersOf(w)['memory::bank::list'](p, h) as Json
          return JSON.parse(JSON.stringify(answer))
        },
      },
    } as never)
    await question('Why did the stock sync fail?')
    expect(asks()).toEqual([['', undefined]])
    expect(read(host, 'how')).toEqual([
      'Enter asks it. This worker also sends it to the model that compares meanings.',
      'Ask it',
    ])
    expect(read(host, 'nothing')[0]).toMatch(/^Type a question/)
    await host.submit('question')
    await host.tick(10)
    expect(asks()).toEqual([
      ['', undefined],
      ['Why did the stock sync fail?', undefined],
    ])
    expect(read(host, 'head')).toEqual(['It will be told 3 memories'])
  })
})

describe('what was left out', () => {
  const close = (reason: string, by: string[]) => ({
    memory: record('s5'),
    bank: SHOP,
    reason,
    by: by.map((word) => ({ word })),
  })

  it('the ones that took every place cut nothing else', async () => {
    const left_out = [close('limit', ['stock', 'sync'])]
    await ask({ question: 'Why did the stock sync fail?' }, world({ preview: { left_out } }))
    expect(read(host, 'fits')).toEqual(['The closest took every place. Nothing else was cut.'])
    expect(host.prop('fits', 'tone')).toBe('muted')
  })

  it('one that shares the words and is not told is not denied', async () => {
    const left_out = [close('ended', ['stock', 'sync'])]
    await ask({ question: 'Why did the stock sync fail?' }, world({ preview: { memories: [], left_out } }))
    expect(read(host, 'nothing')[0]).toBe('The ones that share its words are not told. Each says why below.')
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
