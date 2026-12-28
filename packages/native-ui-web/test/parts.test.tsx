// @vitest-environment jsdom
/** What catalogue 8 adds: Ring, Road, Spine, Tiles, and what Blocks, Timeline, HeatGrid, Sentence, Meter, Chart and Lanes got. */
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { type Rendered, renderApp } from './render-helpers'

const DAY = 86_400_000
/** Tuesday 15 December 2026, 12:00 UTC. */
const NOW = Date.UTC(2026, 11, 15, 12)

let r: Rendered
afterEach(() => {
  r?.unmount()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

/** A page with `body`, whose nodes are all `w` by `h`; `said` gets what `told` was called with. */
async function show(body: string, { w = 400, h = 100, before = '' } = {}) {
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(w)
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(h)
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(w)
  const used = [...new Set(body.match(/(?<=<)[A-Z]\w+/g))].filter((name) => name !== 'Text' && name !== 'Column')
  r = await renderApp(
    `import { createSignal, Column, defineApp, Text, ${used.join(', ')} } from '@iii-dev/native-ui'
    const NOW = ${NOW}
    const day = (n) => NOW + n * ${DAY}
    const [said, say] = createSignal([])
    const told = (...args) => say((all) => [...all, JSON.stringify(args)])
    ${before}
    defineApp({ catalog: 8, pages: { root: () => <Column>${body}<Text testTag="said">{said().join(' ')}</Text></Column> } })`,
    { env: { timeZone: 'UTC', locale: 'en-US' } },
  )
}
const said = () => r.byTag('said').textContent
const at = (tag: string, selector: string) => r.byTag(tag).querySelector<HTMLElement>(selector) as HTMLElement
const all = (tag: string, selector: string) => [...r.byTag(tag).querySelectorAll<HTMLElement>(selector)]
const texts = (tag: string, selector: string) => all(tag, selector).map((e) => e.textContent)
const states = (tag: string, selector = '[data-state]') => all(tag, selector).map((e) => e.dataset.state)

async function click(el: Element, clientX = 0, clientY = 0) {
  act(() => void el.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, clientX, clientY })))
  await r.settle()
}
async function press(el: HTMLElement, ...keys: string[]) {
  act(() => el.focus())
  for (const key of keys) act(() => void el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true })))
  await r.settle()
}

describe('Ring', () => {
  const ARCS = `[{ id: 'a', value: 2, n: 1, parts: [{ state: 'done', value: 2 }], label: 'First' },
    { id: 'b', value: 2, n: 2, parts: [{ state: 'doing', value: 1 }, { state: 'done', value: 1 }], label: 'Second' }]`

  it('draws the whole, an arc for each part of it with its number, and what the middle says', async () => {
    await show(
      `<Ring testTag="ring" label="Webhooks, 3 of 4 done" size={96} hue="teal" text="75" unit="%" detail="3 of 4" numbers
        parts={[{ state: 'todo', value: 1 }, { state: 'done', value: 3 }]} arcs={${ARCS}} />`,
    )
    expect(r.byTag('ring').getAttribute('aria-label')).toBe('Webhooks, 3 of 4 done')
    expect(r.byTag('ring').getAttribute('role')).toBe('img')
    expect(texts('ring', '.nui-ring-text')[0]).toBe('75%')
    expect(all('ring', '.nui-ring-arc').map((e) => e.dataset.arc)).toEqual(['a', 'b'])
    expect(r.byTag('ring').innerHTML).toContain('var(--nui-hue-teal)')
  })

  it('has the hue in the ring of a chip and of a Pin, and their numbers in the ink', async () => {
    await show(
      `<Ring testTag="ring" label="Webhooks" size={200} hue="teal" numbers parts={[{ state: 'done', value: 3 }]} arcs={${ARCS}} />
      <Pin testTag="pin" n={2} hue="teal" />`,
      { w: 200, h: 200 },
    )
    for (const chip of [...all('ring', '.nui-ring-chip'), r.byTag('pin')]) {
      const number = chip.querySelector('text') as SVGTextElement
      expect(number.getAttribute('fill') ?? number.style.fill).toBe('var(--nui-text)')
      const rings = [...chip.querySelectorAll('circle')].map((c) => c.getAttribute('stroke') ?? c.style.stroke)
      expect(rings).toContain('var(--nui-hue-teal)')
    }
    expect(all('ring', '.nui-ring-chip')).toHaveLength(2)
  })

  it('sends the id of the arc nearest to a tap, and of the one the keys are on', async () => {
    await show(
      `<Ring testTag="ring" label="Webhooks" size={96} parts={[{ state: 'done', value: 3 }]} arcs={${ARCS}} selected="b"
        onSelect={(id) => told(id)} />`,
      { w: 96, h: 96 },
    )
    const ring = r.byTag('ring')
    // jsdom has no boxes: from the middle, to the right of it and to the left.
    await click(ring, 46, 0)
    await click(ring, -46, 0)
    expect(said()).toBe('["a"] ["b"]')
    // The one picked is in full, the others stand back.
    expect(at('ring', '[data-arc="a"]').style.opacity || at('ring', '[data-arc="a"]').getAttribute('opacity')).toBe(
      '0.35',
    )
    await press(ring, 'ArrowRight', 'Enter')
    expect(said()).toBe('["a"] ["b"] ["a"]')
  })
})

describe('Road', () => {
  it('goes from the start to today, and in dashes from the day it is due to the one it lands on when that is later', async () => {
    vi.useFakeTimers({ now: NOW, toFake: ['Date'] })
    await show(
      `<Road testTag="late" label="Signed payloads" from={day(-13)} due={day(5)} lands={day(7)} hue="blue"
        words={{ now: 'Today', due: 'Due Dec 20', lands: 'Lands Dec 22' }} />
      <Road testTag="early" label="Security audit" from={day(-13)} due={day(5)} lands={day(3)} words={{ lands: 'Lands Dec 18' }} />
      <Road testTag="bare" label="Bare" from={day(-13)} due={day(5)} />`,
    )
    expect(texts('late', '.nui-road-word')).toEqual(['Today', 'Due Dec 20', 'Lands Dec 22'])
    expect(all('late', '.nui-dashes')).toHaveLength(1)
    expect(all('late', '.nui-due')).toHaveLength(1)
    expect(at('late', '.nui-lands').getAttribute('style')).toContain('--nui-attention')
    expect(at('early', '.nui-lands').getAttribute('style')).toContain('--nui-success')
    expect(texts('early', '.nui-road-word')).toEqual(['Lands Dec 18'])
    expect(texts('bare', '.nui-road-word')).toEqual([])
    expect(all('bare', '.nui-lands')).toHaveLength(0)
    expect(r.byTag('late').getAttribute('aria-label')).toBe('Signed payloads')
  })
})

describe('Blocks', () => {
  const ITEMS = `[{ id: 'a', state: 'done' }, { id: 'b', state: 'review', ask: true, label: 'KAN-58' },
    { id: 'c', state: 'doing', live: true }, { state: 'todo' }]`

  it('with a hue, or square, speaks of states: what waits has a line around it, who is on it a disc', async () => {
    await show(`<Blocks testTag="b" label="4" hue="blue" size="square" side={22} items={${ITEMS}} selected="a" />`)
    expect(states('b', '.nui-part')).toEqual(['done', 'review', 'doing', 'todo'])
    expect(all('b', '.nui-part').map((e) => e.dataset.line)).toEqual(['selected', 'ask', undefined, undefined])
    expect(all('b', '.nui-lines')).toHaveLength(1)
    expect(all('b', '.nui-live')).toHaveLength(1)
    // 22 wide and 5 apart.
    expect(all('b', '.nui-part').map((e) => e.style.left)).toEqual(['0px', '27px', '54px', '81px'])
  })

  it('goes on to further rows, and says how many are over the limit', async () => {
    await show(
      `<Blocks testTag="b" label="80" size="square" side={16} items={Array.from({ length: 80 }, () => ({}))} />`,
      { w: 200 },
    )
    expect(all('b', '.nui-part')).toHaveLength(64)
    expect(texts('b', '.nui-parts-more')).toEqual(['+16'])
    expect(all('b', '.nui-part')[10].style.top).toBe('20px')
  })

  it('with nothing of catalogue 8 is as it was, and in the ink when only its items have some', async () => {
    await show(
      `<Blocks testTag="old" label="2" items={[{ state: 'done' }, { state: 'todo' }]} />
      <Blocks testTag="ink" label="3" items={[{ state: 'past' }, { state: 'done', ask: true }, { state: 'todo' }]} />`,
    )
    expect(all('old', '.nui-block')).toHaveLength(2)
    expect(all('ink', '.nui-part[data-inked]')).toHaveLength(3)
    expect(at('ink', '.nui-part').style.background).toContain('35%')
  })

  it('sends the id of the block nearest to a tap, never one that has none', async () => {
    await show(
      `<Blocks testTag="b" label="4" hue="blue" size="square" side={22} items={${ITEMS}} onSelect={(id) => told(id)} />`,
    )
    await click(r.byTag('b'), 30, 10)
    await click(r.byTag('b'), 90, 10)
    await press(r.byTag('b'), 'ArrowRight', 'Enter')
    expect(said()).toBe('["b"] ["c"] ["b"]')
  })

  it('is as wide as its blocks beside other things', async () => {
    await show(
      `<Row><Blocks testTag="b" label="2" size="square" side={10} items={[{}, {}]} /><Text>Webhooks</Text></Row>`,
    )
    expect(r.byTag('b').style.width).toBe('23px')
  })
})

describe('Timeline', () => {
  const SPANS = `[
    { id: 'm1', label: 'Retry policy', from: day(-20), to: day(-10), parts: [{ state: 'done', value: 14 }], due: day(-10) },
    { id: 'm2', label: 'Signed payloads', detail: '7/12', from: day(-10), due: day(5), lands: day(7), note: 'Dec 22',
      noteTone: 'attention', parts: [{ state: 'done', value: 7 }, { state: 'todo', value: 5 }],
      who: [{ name: 'Backend Engineer', hue: 'blue' }] },
  ]`
  const timeline = (tracks: string, props = '') =>
    `<Timeline testTag="t" from={day(-30)} to={day(30)} now nowLabel="Today" tracks={${tracks}} ${props} />`
  const open = async (tracks: string, props = '', w = 1200) => {
    vi.useFakeTimers({ now: NOW, toFake: ['Date'] })
    await show(timeline(tracks, props), { w, h: 300 })
  }

  it('draws a capsule for each stretch, what is done of it, its day, the way to where it lands and its note', async () => {
    await open(`[{ id: 'w', label: 'Webhooks v2', hue: 'blue', spans: ${SPANS} }]`, 'months')
    expect(texts('t', '.nui-tl-chip')).toEqual(['Today'])
    expect(texts('t', '.nui-tl-month')).toEqual(['November', 'December', 'January'])
    expect(all('t', '.nui-tl-capsule').map((e) => e.dataset.span)).toEqual(['m1', 'm2'])
    expect(all('t', '[data-span="m2"] .nui-tl-part').map((e) => e.dataset.state)).toEqual(['done'])
    expect(all('t', '.nui-due')).toHaveLength(2)
    expect(all('t', '.nui-tl-ghost')).toHaveLength(1)
    expect(texts('t', '.nui-tl-said')).toEqual(['Dec 22'])
    expect(all('t', '.nui-tl-faces .nui-who')).toHaveLength(1)
    // One lies where the other ended: they are on one line, and the lane is as tall as that asks.
    const tops = all('t', '.nui-tl-capsule').map((e) => e.style.top)
    expect(new Set(tops).size).toBe(1)
  })

  it('draws marks with no id, and says the track alone of them', async () => {
    await open(
      `[{ id: 'w', label: 'Backups', hue: 'blue', marks: [{ at: day(-3) }, { at: day(-1), state: 'failed' }, { id: 'next', at: day(4) }] }]`,
      'onSelect={(...it) => told(...it)}',
    )
    expect(all('t', '.nui-tl-mark').map((e) => e.dataset.look)).toEqual(['solid', 'solid', 'hollow'])
    // The lane, then its marks: the one with an id is the only one that is a button of its own.
    expect(all('t', '.nui-tl-lane button')).toHaveLength(2)
    expect(r.byTag('t').textContent).toContain('failed')
  })

  it('puts two that run at once on two lines', async () => {
    await open(
      `[{ id: 'w', label: 'W', spans: [{ id: 'a', from: day(-10), to: day(10) }, { id: 'b', from: day(-5), to: day(12) }] }]`,
    )
    const [a, b] = all('t', '.nui-tl-capsule').map((e) => Number.parseFloat(e.style.top))
    expect(b - a).toBe(44)
  })

  it('writes no words over others where capsules share a line, and says them all', async () => {
    const spans = `Array.from({ length: 14 }, (_, i) => ({ id: 's' + i, from: day(-20 + i), to: day(20 + i), label: 'Part ' + (i + 1) }))`
    await open(`[{ id: 'w', label: 'W', spans: ${spans} }]`)
    expect(all('t', '.nui-tl-capsule')).toHaveLength(14)
    expect(texts('t', '.nui-tl-text')).toEqual(Array.from({ length: 12 }, (_, i) => `Part ${i + 1}`))
    expect(r.byTag('t').textContent).toContain('Part 14, from')
  })

  it('moves words from under the line of now, and leaves those that begin after it, however near', async () => {
    // How far after now the words begin, and how far after their capsule.
    const words = async (from: number) => {
      await open(`[{ id: 'w', label: 'W', spans: [{ id: 'a', from: day(${from}), to: day(28), label: 'Part' }] }]`)
      const left = (selector: string) => Number.parseFloat(at('t', selector).style.left)
      const start = left('.nui-tl-capsule')
      const now = left('.nui-tl-now') + 1 - left('.nui-tl-strip')
      const text = left('.nui-tl-clip') + left('.nui-tl-text')
      r.unmount()
      return { now: Math.round(text - now), start: Math.round(text - start) }
    }
    const near = await words(-0.25)
    expect(near.start).toBe(12)
    expect(near.now).toBeGreaterThan(0)
    expect(near.now).toBeLessThan(12)
    expect((await words(-2)).now).toBe(12)
  })

  it('has on a picked lane an empty track as far from its fill as the others are from the page', () => {
    const css = readFileSync(join(import.meta.dirname, '../src/render/tokens.css'), 'utf8')
    const themes = css.split('[data-theme="light"]')
    for (const theme of [themes[0], themes[1]]) {
      const [track, fill, page, picked] = ['elevated', 'nav-active', 'canvas', 'track-picked'].map((name) =>
        Number.parseInt(theme.match(new RegExp(`--nui-${name}: #(..)`))?.[1] ?? '', 16),
      )
      expect(picked).toBe(track + fill - page)
    }
  })

  it('says in the column a number, how far it is, how it goes and who waits', async () => {
    await open(
      `[{ id: 'w', label: 'Webhooks v2', n: 2, hue: 'blue', end: '55%', parts: [{ state: 'done', value: 24 }, { state: 'todo', value: 20 }],
        detail: '4 days late', detailTone: 'attention', asks: 3, spans: [] }]`,
    )
    const words = r.byTag('t').querySelector('.nui-tl-words')?.textContent
    for (const it of ['Webhooks v2', '2', '55%', '4 days late', '3']) expect(words).toContain(it)
    expect(all('t', '.nui-tl-bar > span').length).toBeGreaterThan(1)
  })

  it('draws a block for each ticket, and a dotted line between two that wait for one answer', async () => {
    const items = `[{ id: 'k1', state: 'done' }, { id: 'k58', state: 'review', ask: true, label: 'KAN-58' }, { id: 'k3' }]`
    await open(
      `[{ id: 'one', label: 'One', hue: 'blue', spans: [{ id: 'm1', from: day(-10), due: day(0), lands: day(4), items: ${items} }] },
        { id: 'two', label: 'Two', hue: 'blue', spans: [{ id: 'm2', from: day(0), due: day(10), items: ${items} }] }]`,
      'onSelect={(...it) => told(...it)}',
    )
    expect(all('t', '.nui-part')).toHaveLength(6)
    expect(all('t', '[data-line="ask"]')).toHaveLength(2)
    // Late, in blocks, the way is a line of dashes to a disc.
    expect(all('t', '.nui-tl-way')).toHaveLength(1)
    expect(all('t', '.nui-lands')).toHaveLength(1)
    expect(all('t', '.nui-tl-links path')).toHaveLength(1)

    const lane = at('t', '[data-track="one"]')
    const block = at('t', '[data-track="one"] [data-block="k58"]')
    const column = Number.parseFloat(at('t', '.nui-tl-strip').style.left)
    const middle = (e: HTMLElement) => Number.parseFloat(e.style.left) + Number.parseFloat(e.style.width) / 2
    await click(lane, column + middle(block), Number.parseFloat(block.style.top) + 4)
    await click(lane, 4, 4)
    expect(said()).toBe('["one","m1","k58"] ["one",null,null]')
  })

  it('sends two things of a lane that has no spans, as before', async () => {
    await open(
      `[{ id: 'cron', label: 'Cron', marks: [{ id: 'x', at: day(-1) }] }]`,
      'onSelect={(...it) => told(it.length, ...it)}',
    )
    await click(at('t', '[data-track="cron"]'), 4, 4)
    expect(said()).toBe('[2,"cron",null]')
  })

  it('walks its lanes and what is on them with the keys', async () => {
    await open(
      `[{ id: 'a', label: 'A', spans: ${SPANS} }, { id: 'b', label: 'B', spans: ${SPANS} }]`,
      'onSelect={(...it) => told(...it)}',
    )
    await press(r.byTag('t'), 'ArrowDown', 'Enter', 'ArrowRight', 'Enter')
    expect(said()).toBe('["b",null,null] ["b","m1",null]')
  })

  it('writes the names over the lanes where it is narrow, and nothing in a capsule when dense', async () => {
    await open(`[{ id: 'w', label: 'Webhooks v2', spans: ${SPANS} }]`, '', 360)
    expect(at('t', '.nui-tl-strip').style.left).toBe('0px')
    r.unmount()
    await open(`[{ id: 'w', label: 'Webhooks v2', spans: ${SPANS} }]`, 'dense')
    expect(texts('t', '.nui-tl-text')).toEqual([])
    expect(texts('t', '.nui-tl-said')).toEqual([])
  })

  it('goes on to the end of the axis for work with no end yet', async () => {
    await open(`[{ id: 'd', label: 'Docs site', spans: [{ id: 'o', open: true, who: [{ name: 'Scribe' }] }] }]`)
    expect(all('t', '.nui-tl-open')).toHaveLength(1)
    expect(all('t', '.nui-tl-capsule')).toHaveLength(0)
  })
})

describe('Tiles', () => {
  const LAYOUTS = `[{ rows: [{ cells: [{ tiles: ['a', 'b'] }] }] }, { from: 600, rows: [{ cells: [{ tiles: ['b'], w: 2 }, { tiles: ['a'] }] }] }]`
  const TILES = `<Tiles testTag="t" gap={12} ids={['a', 'b', 'c']} layouts={${LAYOUTS}}>
    <Card testTag="a"><Text>A</Text></Card><Card testTag="b"><Text>B</Text></Card><Card testTag="c"><Text>C</Text></Card></Tiles>`
  const box = (tag: string) => {
    const { insetInlineStart, top, width, display } = (r.byTag(tag).closest('.nui-tile') as HTMLElement).style
    return { x: Number.parseFloat(insetInlineStart), y: Number.parseFloat(top), w: Number.parseFloat(width), display }
  }

  it('puts the tiles where the layout of its width says, and leaves out the one it doesn’t name', async () => {
    await show(TILES, { w: 912, h: 80 })
    expect(box('b')).toEqual({ x: 0, y: 0, w: 600, display: '' })
    expect(box('a')).toEqual({ x: 612, y: 0, w: 300, display: '' })
    expect(box('c').display).toBe('none')
  })

  it('puts them one under another where it is narrow', async () => {
    await show(TILES, { w: 400, h: 80 })
    expect(box('a')).toEqual({ x: 0, y: 0, w: 400, display: '' })
    expect(box('b')).toEqual({ x: 0, y: 92, w: 400, display: '' })
  })

  it('is read as it is laid out, and moves no element for it: a tile keeps its scroll and what is typed in it', async () => {
    const tiles = `<Tiles testTag="t" ids={['a', 'b']} layouts={[{ rows: [{ cells: turned() ? [{ tiles: ['b'] }, { tiles: ['a'] }] : [{ tiles: ['a'] }, { tiles: ['b'] }] }] }]}>
      <Card testTag="a"><TextField testTag="field" value="" /></Card><Card testTag="b"><Text>B</Text></Card></Tiles>
      <Button testTag="turn" onPress={() => turn(true)}>Turn</Button>`
    await show(tiles, { before: 'const [turned, turn] = createSignal(false)' })
    const tile = (tag: string) => r.byTag(tag).closest('.nui-tile') as HTMLElement
    const order = () => ['a', 'b'].map((tag) => (tile(tag).style as unknown as { readingOrder: string }).readingOrder)
    const before = [tile('a'), tile('b')]
    const field = r.byTag('t').querySelector('input') as HTMLInputElement
    act(() => field.focus())
    before[0].scrollTop = 40
    expect(order()).toEqual(['0', '1'])
    const moved = vi.spyOn(Node.prototype, 'insertBefore')
    await click(r.byTag('turn'))
    expect(order()).toEqual(['1', '0'])
    expect([tile('a'), tile('b')]).toEqual(before)
    expect(moved.mock.calls.filter(([node]) => (node as Element).classList?.contains('nui-tile'))).toEqual([])
    expect([document.activeElement, before[0].scrollTop]).toEqual([field, 40])
  })
})

describe('Spine', () => {
  it('has a day, a mark and a thing for each row, and today across', async () => {
    await show(`<Spine testTag="s" items={[{ label: 'Dec 1', detail: 'done', mark: 'done' }, { label: 'Today', mark: 'now' }, { label: 'Dec 19', mark: 'due' }]}>
      <Text>Retry policy</Text><Text>7 working</Text><Text>Read from both</Text><Text>One with no item</Text></Spine>`)
    expect(all('s', '.nui-spine-row')).toHaveLength(4)
    expect(texts('s', '.nui-spine-chip')).toEqual(['Today'])
    expect(all('s', '.nui-spine-done')).toHaveLength(1)
    expect(all('s', '.nui-spine-mark .nui-due')).toHaveLength(1)
    expect(all('s', '.nui-spine-row')[2].textContent).toContain('Read from both')
  })
})

describe('HeatGrid', () => {
  const cells = `[{ r: 0, c: 0, level: 1 }, { r: 1, c: 2, level: 0.5, label: '3 done' }, { r: 1, c: 3, ahead: true }]`
  const small = `rows={['Mon', 'Tue']} columns={['1', '2', '3', '4']} cells={${cells}}`

  it('is a pulse of small cells with `cell`: no words, the days to come in dashes', async () => {
    await show(`<HeatGrid testTag="h" a11yLabel="Done" ${small} cell={16} ink />`, { w: 76, h: 36 })
    expect(all('h', '.nui-heat-cell')).toHaveLength(8)
    expect(texts('h', '.nui-heat-name')).toEqual([])
    expect(all('h', '[data-ahead] rect')).toHaveLength(1)
    expect(at('h', '[data-cell="0 0"]').style.width).toBe('16px')
    expect(at('h', '[data-cell="0 0"]').style.background).toContain('var(--nui-text) 100%')
    expect(at('h', '[data-cell="1 2"]').getAttribute('aria-label')).toBe('Tue, 3, 3 done')
  })

  it('has no cell under 10', async () => {
    await show(`<HeatGrid testTag="h" ${small} cell={2} />`, { w: 38, h: 24 })
    expect(new Set(all('h', '.nui-heat-cell').map((e) => e.style.width))).toEqual(new Set(['10px']))
    expect(all('h', '.nui-heat-cell')).toHaveLength(6)
  })

  it('keeps the last weeks where there is no room for all of them', async () => {
    await show(`<HeatGrid testTag="h" ${small} cell={16} onSelect={(...it) => told(...it)} />`, { w: 38, h: 36 })
    expect(all('h', '.nui-heat-cell').map((e) => e.dataset.cell)).toEqual(['0 2', '0 3', '1 2', '1 3'])
    await click(r.byTag('h'), 25, 25)
    expect(said()).toBe('[1,3]')
  })

  it('has the names of its rows and columns without it, as in catalogue 5', async () => {
    await show(
      `<HeatGrid testTag="h" ${small} details={['24 done', null]} selected={[1, 2]} onSelect={(...it) => told(...it)} />`,
    )
    expect(texts('h', '.nui-heat-name')).toEqual(['Mon24 done', 'Tue'])
    expect(texts('h', '.nui-heat-head')).toEqual(['1', '2', '3', '4'])
    expect(at('h', '[data-selected]').dataset.cell).toBe('1 2')
    await press(r.byTag('h'), 'ArrowUp', 'ArrowRight', 'Enter')
    expect(said()).toBe('[0,3]')
  })
})

describe('Sentence', () => {
  const PARTS = `['With', { id: 'agents', text: '4 agents', step: true, label: 'Agents' }, 'it lands on', { id: 'day', text: 'Jan 9' }, ',', { text: '4 days late', tone: 'attention' }, '.']`

  it('writes its parts as one text, some of it in a tone', async () => {
    await show(`<Sentence testTag="s" parts={${PARTS}} />`)
    expect(r.byTag('s').textContent).toBe('With 4 agents it lands on Jan 9, 4 days late.')
    expect(all('s', '.nui-sentence-ink').at(-1)?.style.color).toBe('var(--nui-attention)')
    // Nobody listens: no signs to press.
    expect(all('s', 'button')).toHaveLength(0)
  })

  it('goes up and down in place, and opens a gap', async () => {
    await show(
      `<Sentence testTag="s" parts={${PARTS}} active="day" onChange={(...it) => told(...it)} onSelect={(id) => told(id)} />`,
    )
    const [less, more] = all('s', '.nui-sentence-sign')
    await click(less)
    await click(more)
    await click(at('s', '[data-slot="day"]'))
    await press(at('s', '[role="spinbutton"]'), 'ArrowUp', 'ArrowDown')
    expect(said()).toBe('["agents",-1] ["agents",1] ["day"] ["agents",1] ["agents",-1]')
    expect(at('s', '[data-active]').textContent).toBe('Jan 9')
  })

  it('stops at its least and at its most', async () => {
    await show(
      `<Sentence testTag="s" parts={[{ id: 'n', text: '1 agent', step: true, min: true }]} onChange={(...it) => told(...it)} />`,
    )
    expect(all('s', '.nui-sentence-sign').map((e) => (e as HTMLButtonElement).disabled)).toEqual([true, false])
    await press(at('s', '[role="spinbutton"]'), 'ArrowDown')
    expect(said()).toBe('')
  })
})

describe('Meter', () => {
  it('shows how far each part of one thing is, and sends the one picked', async () => {
    await show(
      `<Meter testTag="m" values={[24, 3, 4]} max={44} hues={['blue', 'blue', 'blue']} states={['done', 'review', 'doing']}
        labels={['Done', 'In review', 'In progress']} legend selected={1} onSelect={(i) => told(i)} />`,
    )
    expect(states('m', '.nui-meter-piece[data-state]')).toEqual(['done', 'review', 'doing'])
    expect(all('m', '.nui-meter-bar .nui-lines')).toHaveLength(1)
    const legend = all('m', '.nui-data-legend-item')
    expect(legend.map((e) => e.style.opacity)).toEqual(['0.35', '', '0.35'])
    await click(legend[2])
    await click(at('m', '.nui-meter-bar'), 10, 2)
    expect(said()).toBe('[2] [0]')
  })
})

describe('Chart', () => {
  it('goes on in dashes to the day it lands, with how sure that is', async () => {
    await show(
      `<Chart testTag="c" series={[[40, 40, 44], [0, 12, 24]]} ahead={[[44, 44], [34, 44]]} tones={['secondary', null]}
        hues={[null, 'blue']} cone={{ series: 1, low: [30, 40], high: [38, 44] }} endLabels={['44 in all', '24 done']}
        marks={[{ x: 3, kind: 'due' }, { x: 4, kind: 'lands', tone: 'attention', label: 'Jan 9' }]}
        axes ticks={[{ x: 0, label: 'Nov' }, { x: 3, label: 'Jan' }]} />`,
    )
    expect(all('c', '.nui-chart-ahead')).toHaveLength(2)
    expect(all('c', '.nui-chart-ahead[data-toned]')).toHaveLength(1)
    expect(all('c', '.nui-chart-cone')).toHaveLength(1)
    expect(all('c', '.nui-chart-now')).toHaveLength(1)
    expect(all('c', '.nui-chart-day').map((e) => e.dataset.kind)).toEqual(['due', 'lands'])
    expect(texts('c', '.nui-chart-words')).toContain('Jan 9')
    expect(texts('c', '.nui-chart-words')).toContain('24 done')
    expect(texts('c', '.nui-chart-x')).toEqual(['Nov', 'Jan'])
    // The line that was ends where the one to come begins.
    const [line, ahead] = all('c', '[data-series="1"] .nui-chart-line').map((e) => e.getAttribute('d') ?? '')
    expect(ahead.split(/[CL]/)[0]).toBe(
      `M${line
        .split(/[ C,L]/)
        .slice(-2)
        .join(' ')}`,
    )
  })

  it('has neither the labels nor the hairlines of its range with yLabels false', async () => {
    const chart = (tag: string, more = '') =>
      `<Chart testTag="${tag}" series={[3, 5, 4]} labels={['Mon', 'Tue', 'Wed']} axes ${more} />`
    await show(chart('with') + chart('without', 'yLabels={false}'))
    const drawn = (tag: string) =>
      ['.nui-chart-y', '.nui-chart-hairline', '.nui-chart-x'].map((c) => all(tag, c).length)
    expect(drawn('with').slice(0, 2)).toEqual([2, 2])
    expect(drawn('without').slice(0, 2)).toEqual([0, 0])
    expect(drawn('without')[2]).toBeGreaterThan(0)
  })

  it('says each bar’s value, stands back the ones that were, and marks a day of none', async () => {
    await show(
      `<Chart testTag="c" kind="bar" series={[3, 0, 5]} highlight={2} values zeros tones={[null, null, 'danger']} />`,
    )
    expect(texts('c', '.nui-chart-value')).toEqual(['3', '0', '5'])
    expect(all('c', '.nui-chart-bar').map((e) => e.style.opacity)).toEqual(['0.45', '0.45', ''])
    expect(all('c', '.nui-chart-bar').map((e) => e.style.fill)).toEqual([
      '',
      'var(--nui-faint)',
      'var(--nui-destructive-text)',
    ])
  })
})

describe('Lanes', () => {
  const LANES = `<Lanes testTag="l" titles={['To do', 'Doing', 'Done']} counts={['7', '4', '24']} laneWidth={280}
    marks={[{ state: 'todo' }, { state: 'doing', hue: 'blue' }, { icon: 'circle-check', tone: 'success' }]}
    folded={[false, false, true]} onSelect={(i) => told(i)}><Text>One</Text><Text>Two</Text><Text>Three</Text></Lanes>`

  it('folds a lane to a strip that opens with a tap, and the others share what it leaves', async () => {
    await show(LANES, { w: 1072, h: 600 })
    expect(all('l', '.nui-lane-column').map((e) => e.style.width)).toEqual(['500px', '500px', '48px'])
    expect(all('l', '.nui-lane-mark')).toHaveLength(3)
    expect(states('l', '.nui-lane-mark .nui-part')).toEqual(['todo', 'doing'])
    await click(at('l', '.nui-lane-folded'))
    expect(said()).toBe('[2]')
    expect(at('l', '.nui-lane-folded').getAttribute('aria-label')).toBe('Done, 24')
  })

  it('takes a card let go over a folded lane, at the end of its List', async () => {
    const list = (name: string) =>
      `<List testTag="${name}" source={${name}} dragGroup="cards" onDrop={(key, index) => told('${name}', key, index)}
        templates={[(t) => <Text>{t.name}</Text>]} />`
    await show(
      `<Lanes testTag="l" titles={['To do', 'Done']} laneWidth={280} folded={[false, true]}>${list('todo')}${list('done')}</Lanes>`,
      {
        w: 800,
        h: 600,
        before: `import { createList } from '@iii-dev/native-ui'
          const all = (...names) => {
            const list = createList({ key: 'name' })
            list.set(names.map((name) => ({ name })))
            return list
          }
          const [todo, done] = [all('a', 'b'), all('c', 'd')]`,
      },
    )
    const drag = (el: Element, type: string) => {
      const e = Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
        dataTransfer: { setData() {}, effectAllowed: '', dropEffect: '' },
      })
      act(() => void el.dispatchEvent(e))
      return e.defaultPrevented
    }
    const strip = at('l', '.nui-lane-folded')
    expect(drag(strip, 'dragover')).toBe(false)
    drag(at('todo', '[data-row-index="1"]'), 'dragstart')
    expect(drag(strip, 'dragover')).toBe(true)
    drag(strip, 'drop')
    await r.settle()
    expect(said()).toBe('["done","b",2]')
  })

  it('shows them all as pages where it is narrow, their marks in the tabs', async () => {
    await show(LANES, { w: 390, h: 600 })
    expect(all('l', '.nui-lane-folded')).toHaveLength(0)
    expect(all('l', '[role="tab"] .nui-lane-mark')).toHaveLength(3)
  })
})

describe('Pin', () => {
  it('is as large as it is told', async () => {
    await show(`<Pin testTag="p" n={2} hue="blue" size={36} /><Pin testTag="big" n={2} size={90} />`)
    expect(at('p', 'svg').getAttribute('width')).toBe('36')
    expect(at('big', 'svg').getAttribute('width')).toBe('40')
  })
})

describe('examples/catalog8', () => {
  it('draws every page it has, and leaves nothing of it out', async () => {
    const entry = join(dirname(fileURLToPath(import.meta.url)), '../../native-ui/examples/catalog8/src/app.tsx')
    r = await renderApp(`import ${JSON.stringify(entry)}`)
    const pages = r.host.getState().ready?.pages.map((p) => p.name) ?? []
    expect(pages.length).toBeGreaterThan(20)
    for (const page of pages.filter((p) => p !== 'root')) {
      await click(r.byTag(`open-${page}`))
      const { failure, deck } = r.host.getState()
      expect([page, failure, deck.length]).toEqual([page, null, 2])
      act(() => r.host.back())
      await r.settle()
    }
    const missing = r.host.logs.map((l) => l.text).filter((text) => text.includes('not drawn'))
    expect(missing).toEqual(['Slider is not drawn in the browser preview'])
  }, 60_000)
})
