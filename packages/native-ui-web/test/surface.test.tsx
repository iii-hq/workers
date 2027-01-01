// @vitest-environment jsdom
/** Catalogue 7 in the browser: what a Canvas says and draws, the small pieces, a page of its own size, files that go out. */
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type CallHandler, catalog, HostError, type Json, typesByName } from '../src/host'
import { ALL_COMPONENTS } from '../src/render/components'
import { NativeUiStill } from '../src/render/still'
import { createInlineVm } from './helpers'
import { type Rendered, renderApp } from './render-helpers'

/** Every box measures this, as under jsdom nothing does. */
const SIZE = { w: 400, h: 600 }

let r: Rendered
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(SIZE.w)
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(SIZE.h)
})
afterEach(() => {
  r?.unmount()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const PICTURE = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
const asked: Record<string, Json>[] = []
beforeEach(() => {
  asked.length = 0
})
/** test::file, as a worker answers: by `path`, a part at a time. */
const file: CallHandler = (payload) => {
  const { path, offset, length } = payload as { path: string; offset: number; length: number }
  asked.push(payload as Record<string, Json>)
  if (path === 'gone.png') throw new HostError('not_found', 'There is no gone.png')
  const html = path.endsWith('.html')
  const bytes = html
    ? Buffer.from(`<!doctype html><title>${path}</title><a href="pay.html">Pay</a>`)
    : Buffer.from(PICTURE, 'base64')
  return {
    data: bytes.subarray(offset, offset + length).toString('base64'),
    size: bytes.length,
    mime: html ? 'text/html' : 'image/png',
  }
}

const app = (body: string, imports = '') => `
import { Button, Blocks, Canvas, Column, Compare, createList, createSignal, defineApp, defineWidget, HtmlView, iii, List, Page, Pin, Text, Widget ${imports} } from '@iii-dev/native-ui'
const file = (path, key) => ({ fn: 'test::file', payload: { path }, ...(key ? { key } : {}) })
const [said, say] = createSignal([])
const told = (...args) => say((all) => [...all, args.join(' ')])
const Said = () => <Text testTag="said">{said().join(' | ')}</Text>
${body}
`
const show = async (body: string, options: Parameters<typeof renderApp>[1] = {}, imports = '') => {
  r = await renderApp(app(body, imports), { calls: { 'test::file': file }, ownPages: true, ...options })
  expect(r.host.tree.violations).toEqual([])
  return r
}
/** The host's notes that it keeps an app's pages to their labels. */
const kept = () => r.host.logs.filter((entry) => entry.text.includes('ownPages'))
const said = () => r.byTag('said').textContent?.split(' | ').filter(Boolean) ?? []
const point = (el: Element, type: string, [clientX, clientY]: number[], more: object = {}) =>
  act(async () => {
    el.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, clientX, clientY, button: 0, ...more }))
    await new Promise((done) => setTimeout(done, 5))
  })
const tap = async (el: Element, at: number[]) => {
  await point(el, 'pointerdown', at)
  await point(el, 'pointerup', at)
}
const key = (el: Element, name: string) =>
  act(async () => {
    el.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true }))
    await new Promise((done) => setTimeout(done, 5))
  })
/** Waits until `check` holds: what the script heard comes back a few turns later, more of them on a busy machine. */
const soon = async (check: () => void) => {
  for (let turns = 0; ; turns++) {
    try {
      return check()
    } catch (e) {
      if (turns === 100) throw e
      await r.settle()
    }
  }
}
const wait = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)))
const placeOf = (el: Element | null) => {
  const { left, top, width, height } = (el as HTMLElement).style
  return [left, top, width, height].map((v) => Math.round(Number.parseFloat(v) * 100) / 100)
}

const CANVAS = `
const BOARDS = [
  { id: 'cart', title: 'Cart', playable: true, x: 0, y: 0, w: 100, h: 200, files: [{ w: 50, ...file('a.png', 'k1') }, { w: 400, ...file('b.png', 'k2') }] },
  { id: 'pay', title: 'Payment', x: 200, y: 0, w: 100, h: 200, state: 'planned', files: [{ w: 50, ...file('c.png') }] },
]
const [selected, select] = createSignal(null)
const [view, setView] = createSignal({ x: 0, y: 0, w: 400, h: 600, pad: 0 })
const [playing, play] = createSignal(null)
defineApp({ catalog: 7, pages: { root: () => (
  <Page actions={<><Button testTag="closer" text="Closer" onPress={() => setView({ by: 2 })} /><Button testTag="play" text="Play" onPress={() => play({ board: 'cart', src: file('cart.html'), page: { w: 400, h: 800 } })} /></>}>
    <Canvas testTag="canvas" weight={1} label="Checkout" boards={BOARDS} selected={selected()} view={view()} playing={playing()}
      labels={[{ id: 'way', x: 0, y: 300, text: 'The way' }]}
      pins={[{ id: 'n1', board: 'cart', x: 0.5, y: 0.5, n: 1 }, { id: 'n2', board: 'nowhere', x: 0, y: 0, n: 2 }]}
      bar={<Button testTag="go" text="Go" />}
      onPress={(...a) => { told('press', ...a); select(a[0]) }} onSelect={(id) => { told('select', id); select(id) }} onOpen={(id) => told('open', id)}
      onLongPress={(...a) => told('long', ...a)} onRegion={(...a) => told('region', ...a)} onReady={() => told('ready')} onDismiss={() => { told('dismiss'); play(null) }} onLink={(h) => told('link', h)} onError={(m) => told('error', m)} />
    <Said />
  </Page>
) } })`

describe('Canvas', () => {
  it('draws the boards where the arithmetic says, and asks for the width it needs', async () => {
    await show(CANVAS)
    const canvas = r.byTag('canvas')
    await soon(() => expect(said()).toEqual(['region 0 0 400 600 1']))
    expect(placeOf(canvas.querySelector('[data-board="cart"]'))).toEqual([0, 0, 100, 200])
    expect(placeOf(canvas.querySelector('[data-board="pay"]'))).toEqual([200, 0, 100, 200])
    // 100 px wide on this screen: the first that is wide enough, and nothing for the planned one.
    expect(asked.map((a) => a.path)).toEqual(['b.png'])
    expect(canvas.querySelector('[data-board="cart"] img')?.getAttribute('src')).toBe(
      `data:image/png;base64,${PICTURE}`,
    )
    expect(canvas.querySelectorAll('.nui-canvas-pin')).toHaveLength(1)
    expect(canvas.querySelector('[data-board="pay"]')?.getAttribute('aria-label')).toBe('Payment, empty')
  })

  it('lays quiet lines over a board being drawn, and strong ones over a block', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <Canvas testTag="canvas" weight={1} label="Checkout" boards={[{ id: 'a', x: 0, y: 0, w: 100, h: 200, state: 'drawing' }]} />
      <Blocks testTag="blocks" label="1 of 1" items={[{ state: 'doing' }]} /></Page> } })`)
    const hatch = (tag: string) => r.byTag(tag).querySelector<HTMLElement>('.nui-hatch')?.dataset.on
    await soon(() => expect(r.byTag('canvas').querySelector('.nui-hatch')).not.toBeNull())
    expect([hatch('canvas'), hatch('blocks')]).toEqual(['board', undefined])
  })

  it('tells a tap by what is under it: a pin, a title, a label, a board, nothing', async () => {
    await show(CANVAS)
    const canvas = r.byTag('canvas')
    await tap(canvas, [60, 110])
    await tap(canvas, [250, 50])
    await tap(canvas.querySelector('[data-label="way"]') as Element, [20, 280])
    await tap(canvas, [150, 500])
    await soon(() => expect(said().slice(1)).toEqual(['open n1', 'press pay 0.5 0.25', 'select way', 'press  150 500']))
    await point(canvas, 'contextmenu', [210, 100])
    await soon(() => expect(said().at(-1)).toBe('long pay 0.1 0.5'))
  })

  it('plays from the arrow in a title, selects from the rest of it, and from all of it when play is not heard', async () => {
    const plays = (more: string) => `defineApp({ catalog: 7, pages: { root: () => <Page>
      <Canvas testTag="canvas" weight={1} label="Checkout" view={{ x: 0, y: 0, w: 400, h: 600, pad: 0 }} onSelect={(id) => told('select', id)} ${more}
        boards={[{ id: 'cart', title: 'Cart', playable: true, x: 50, y: 100, w: 100, h: 200 }, { id: 'pay', title: 'Payment', x: 250, y: 100, w: 100, h: 200 }]} />
      <Said /></Page> } })`
    await show(plays("onPlay={(id) => told('play', id)}"))
    for (const at of [
      [54, 86],
      [89, 70],
      [92, 86],
      [254, 86],
    ])
      await tap(r.byTag('canvas'), at)
    await soon(() => expect(said()).toEqual(['play cart', 'play cart', 'select cart', 'select pay']))
    r.unmount()
    await show(plays(''))
    await tap(r.byTag('canvas'), [54, 86])
    await soon(() => expect(said()).toEqual(['select cart']))
  })

  it('leaves a view that holds where it is when the selection goes: the bar’s room stays until the next', async () => {
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
      return this.classList.contains('nui-canvas-bar') ? 44 : SIZE.h
    })
    await show(`
      const [selected, select] = createSignal('cart')
      const [view, setView] = createSignal({ boards: ['cart'] })
      defineApp({ catalog: 7, pages: { root: () => <Page>
        <Button testTag="none" text="None" onPress={() => select(null)} /><Button testTag="again" text="Again" onPress={() => setView({ boards: ['cart'] })} />
        <Canvas testTag="canvas" weight={1} label="Checkout" boards={[{ id: 'cart', x: 0, y: 0, w: 100, h: 800 }]} selected={selected()} view={view()} bar={<Button text="Go" />} /></Page> } })`)
    const place = () => placeOf(r.byTag('canvas').querySelector('[data-board="cart"]'))
    const bar = () => r.byTag('canvas').querySelector('.nui-canvas-bar')
    await soon(() => expect(bar()).not.toBeNull())
    const beside = place()
    act(() => r.byTag('none').click())
    await soon(() => expect(bar()).toBeNull())
    await r.settle()
    expect(place()).toEqual(beside)
    act(() => r.byTag('again').click())
    await soon(() => expect(place()[3]).toBeGreaterThan(beside[3]))
  })

  it('leaves the one of a double tap where it is too', async () => {
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
      return this.classList.contains('nui-canvas-bar') ? 44 : SIZE.h
    })
    await show(`
      const [selected, select] = createSignal('cart')
      defineApp({ catalog: 7, pages: { root: () => <Page><Button testTag="none" text="None" onPress={() => select(null)} />
        <Canvas testTag="canvas" weight={1} label="Checkout" selected={selected()} bar={<Button text="Go" />}
          boards={[{ id: 'cart', x: 0, y: 0, w: 100, h: 800 }, { id: 'pay', x: 1000, y: 0, w: 100, h: 800 }]} /></Page> } })`)
    const canvas = r.byTag('canvas')
    const place = () => placeOf(canvas.querySelector('[data-board="cart"]'))
    await soon(() => expect(canvas.querySelector('.nui-canvas-bar')).not.toBeNull())
    const all = place()
    const at = [all[0] + all[2] / 2, all[1] + all[3] / 2]
    await tap(canvas, at)
    await tap(canvas, at)
    await soon(() => expect(place()[3]).toBeGreaterThan(all[3]))
    await soon(() => expect(canvas.querySelector('.nui-canvas-bar')).not.toBeNull())
    const near = place()
    act(() => r.byTag('none').click())
    await soon(() => expect(canvas.querySelector('.nui-canvas-bar')).toBeNull())
    await r.settle()
    expect(place()).toEqual(near)
  })

  it('draws a done pin smaller, unless it is the one that is open', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <Canvas testTag="canvas" weight={1} label="Checkout" boards={[{ id: 'a', x: 0, y: 0, w: 300, h: 300 }]} onOpen={(id) => told('open', id)}
        pins={[{ id: 'n1', board: 'a', x: 0.2, y: 0.5, n: 1 }, { id: 'n2', board: 'a', x: 0.5, y: 0.5, n: 2, state: 'done' }, { id: 'n3', board: 'a', x: 0.8, y: 0.5, n: 3, state: 'done', active: true }]} />
      <Pin testTag="pin" n={2} state="done" /><Said /></Page> } })`)
    const across = (el: Element) => [...el.querySelectorAll('svg.nui-pin')].map((svg) => svg.getAttribute('width'))
    await soon(() => expect(across(r.byTag('canvas'))).toEqual(['31', '23', '36']))
    expect(across(r.byTag('pin'))).toEqual(['24'])
    // And as easy to tap: 24 dp from its middle.
    const [left, top, w, h] = placeOf(r.byTag('canvas').querySelector('[data-board="a"]'))
    await tap(r.byTag('canvas'), [left + w / 2, top + h / 2 + 23])
    await soon(() => expect(said()).toEqual(['open n2']))
  })

  it('goes to the board of a double tap, which is told once', async () => {
    await show(CANVAS)
    const canvas = r.byTag('canvas')
    await tap(canvas, [250, 50])
    await tap(canvas, [250, 50])
    await wait(500)
    expect(said().filter((s) => s.startsWith('press'))).toHaveLength(1)
    const [, , width] = placeOf(canvas.querySelector('[data-board="pay"]'))
    expect(width).toBeGreaterThan(200)
    await soon(() => expect(said().at(-1)).toMatch(/^region /))
  })

  it('moves with a drag, which is no tap, and says where it came to rest once', async () => {
    await show(CANVAS)
    const canvas = r.byTag('canvas')
    await point(canvas, 'pointerdown', [250, 50])
    await point(canvas, 'pointermove', [230, 40])
    await point(canvas, 'pointermove', [200, 30])
    await point(canvas, 'pointerup', [200, 30])
    await wait(200)
    await soon(() => expect(said().slice(1)).toEqual(['region 50 20 400 600 1']))
  })

  it('moves 64 for a notch of a mouse that counts three lines, and as far as it says for one that says it', async () => {
    await show(CANVAS)
    const canvas = r.byTag('canvas')
    for (const [turn, at] of [
      [{ deltaY: 3, deltaMode: 1 }, 'region 0 64 400 600 1'],
      [{ deltaY: -30 }, 'region 0 34 400 600 1'],
      [{ deltaY: 3, deltaMode: 1, ctrlKey: true, clientX: 0, clientY: 0 }, / 0\.7659\d*$/],
    ] as const) {
      act(() => void canvas.dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, ...turn })))
      await wait(200)
      await soon(() => expect(said().at(-1)).toMatch(at))
    }
  })

  it('stops pointing with Escape', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => {
      const [mode, setMode] = createSignal('point')
      return <Page><Canvas testTag="canvas" weight={1} label="Checkout" mode={mode()} boards={[{ id: 'a', x: 0, y: 0, w: 100, h: 200 }]}
        onDismiss={() => { told('dismiss'); setMode('browse') }} /><Said /></Page> } } })`)
    const canvas = r.byTag('canvas')
    await key(canvas, 'Escape')
    await soon(() => expect(said()).toEqual(['dismiss']))
    await soon(() => expect(canvas.dataset.mode).toBe('browse'))
    // It is the page's own again.
    await key(canvas, 'Escape')
    await wait(50)
    expect(said()).toEqual(['dismiss'])
  })

  it('takes the same step each time the script asks for it', async () => {
    await show(CANVAS)
    for (const zoom of [2, 4]) {
      act(() => r.byTag('closer').click())
      await wait(500)
      await soon(() => expect(said().at(-1)).toMatch(new RegExp(` ${zoom}$`)))
    }
  })

  it('selects with the arrows, and keeps the bar by what is selected', async () => {
    await show(CANVAS)
    const canvas = r.byTag('canvas')
    expect(canvas.querySelector('.nui-canvas-bar')).toBeNull()
    await tap(canvas, [10, 190])
    await soon(() => expect(said().at(-1)).toMatch(/^press cart /))
    await key(canvas, 'ArrowRight')
    await soon(() => expect(said().at(-1)).toBe('select pay'))
    await key(canvas, 'ArrowRight')
    await soon(() => expect(said().at(-1)).toBe('select pay'))
    expect(canvas.querySelector('.nui-canvas-bar [data-testid="go"]')).not.toBeNull()
  })

  it('plays a page in the place of its board, at the size it is laid out at, sealed', async () => {
    await show(CANVAS)
    act(() => r.byTag('play').click())
    await wait(200)
    const canvas = r.byTag('canvas')
    await soon(() => expect(canvas.dataset.moving).toBeUndefined())
    const page = canvas.querySelector('.nui-canvas-page') as HTMLElement
    const frame = page.querySelector('iframe') as HTMLIFrameElement
    expect(placeOf(page)).toEqual(placeOf(canvas.querySelector('[data-board="cart"]')))
    expect([frame.style.width, frame.style.height, frame.style.transform]).toEqual(['400px', '800px', 'scale(0.6625)'])
    expect(frame.getAttribute('sandbox')).toBe('allow-scripts')
    expect(frame.getAttribute('srcdoc')).toMatch(/default-src 'none'.*frame-src 'none'.*sandbox="allow-scripts"/s)
    // No pin over it.
    expect(canvas.querySelectorAll('.nui-canvas-pin')).toHaveLength(0)
    act(() => void frame.dispatchEvent(new Event('load')))
    // Nobody but the host's own script in the page tells of a link.
    await act(async () => window.postMessage({ link: 'forged' }, '*'))
    await key(canvas, 'Escape')
    await wait(20)
    // It got ready on its way there; the region is told at rest.
    const others = () => said().filter((line) => !line.startsWith('region'))
    await soon(() => expect(others()).toEqual(['ready', 'dismiss']))
    expect(canvas.querySelector('iframe')).toBeNull()
  })

  it('keeps the board’s picture when the host doesn’t say its pages are its own', async () => {
    await show(CANVAS, { ownPages: undefined })
    const canvas = r.byTag('canvas')
    await soon(() => expect(canvas.querySelector('[data-board="cart"] img')).not.toBeNull())
    expect(kept()).toHaveLength(0)
    act(() => r.byTag('play').click())
    await wait(200)
    await soon(() => expect(canvas.dataset.moving).toBeUndefined())
    expect(canvas.querySelectorAll('iframe, .nui-canvas-page')).toHaveLength(0)
    expect(asked.map((a) => a.path)).toEqual(['b.png'])
    expect(placeOf(canvas.querySelector('[data-board="cart"]'))).toEqual([0, 0, 100, 200])
    expect(canvas.querySelector('[data-board="cart"] img')).not.toBeNull()
    expect(canvas.querySelectorAll('.nui-canvas-pin')).toHaveLength(1)
    expect(kept()).toHaveLength(1)
  })

  it('goes to a board that starts to play too small to read, no larger than its page, and leaves it to the person', async () => {
    await show(`
      const [playing, play] = createSignal(null)
      const [under, setUnder] = createSignal(300)
      defineApp({ catalog: 7, pages: { root: () => <Page>
        <Button testTag="play" text="Play" onPress={() => play({ board: 'a', src: file('cart.html'), page: { w: 240 } })} />
        <Button testTag="room" text="Room" onPress={() => setUnder(0)} />
        <Canvas testTag="canvas" weight={1} label="Checkout" boards={[{ id: 'a', x: 0, y: 0, w: 100, h: 200 }, { id: 'b', x: 300, y: 0, w: 100, h: 200 }]}
          view={{ x: 0, y: 0, w: 400, h: 100, pad: 0 }} inset={{ bottom: under() }} playing={playing()} /></Page> } })`)
    const canvas = r.byTag('canvas')
    const width = () => placeOf(canvas.querySelector('[data-board="a"]'))[2]
    await soon(() => expect(width()).toBe(100))
    // Whole, and its page at 100 / 240: to it, as large as 300 dp allow.
    act(() => r.byTag('play').click())
    await soon(() => expect(width()).toBe(126))
    // With all the room there is, its page is at its own size: the board alone would be 276 dp wide.
    act(() => r.byTag('room').click())
    await soon(() => expect(width()).toBe(240))
    // The person's own move is theirs, however small.
    for (let i = 0; i < 5; i++) await key(canvas, '-')
    await wait(20)
    expect(width()).toBeLessThan(120)
  })

  it('draws a title and its arrow over a board of 64 dp, and neither over a narrower one', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <Canvas testTag="canvas" weight={1} label="Checkout" selected={['a', 'b']} view={{ x: -50, y: -50, w: 400, h: 600, pad: 0 }} onSelect={(id) => told('select', id)} onPress={(id) => told('press', id)}
        boards={[{ id: 'a', title: 'Cart', playable: true, x: 0, y: 40, w: 64, h: 200 }, { id: 'b', title: 'Payment', playable: true, x: 200, y: 0, w: 63, h: 200 }]} /><Said /></Page> } })`)
    const canvas = r.byTag('canvas')
    await soon(() => expect(canvas.querySelectorAll('.nui-canvas-title')).toHaveLength(1))
    expect(canvas.querySelector('.nui-canvas-title')?.textContent).toBe('Cart')
    // Only the title that is drawn counts for the outline, and only it is there to tap.
    expect(placeOf(canvas.querySelector('.nui-canvas-outline'))).toEqual([43, 43, 277, 254])
    await tap(canvas, [60, 76])
    await wait(400)
    await tap(canvas, [260, 36])
    await soon(() =>
      expect(said().map((line) => line.split(' ').slice(0, 2).join(' '))).toEqual(['select a', 'press ']),
    )
  })

  it('starts at a board that plays from the first, and leaves a view that came with it', async () => {
    for (const [view, width] of [
      ['', 240],
      ['view={{ all: true }}', 88],
    ]) {
      await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
        <Canvas testTag="canvas" weight={1} label="Checkout" boards={[{ id: 'a', x: 0, y: 0, w: 100, h: 200 }, { id: 'b', x: 300, y: 0, w: 100, h: 200 }]}
          ${view} playing={{ board: 'a', src: file('cart.html'), page: { w: 240 } }} /></Page> } })`)
      await soon(() => expect(placeOf(r.byTag('canvas').querySelector('[data-board="a"]'))[2]).toBe(width))
      r.unmount()
    }
  })

  it('draws one line around several, over their titles, and one around a board under its own', async () => {
    await show(`
      const [selected, select] = createSignal(['a', 'b'])
      defineApp({ catalog: 7, pages: { root: () => <Page><Button testTag="one" text="One" onPress={() => select('b')} />
        <Canvas testTag="canvas" weight={1} label="Checkout" selected={selected()} view={{ x: -50, y: -50, w: 400, h: 600, pad: 0 }}
          boards={[{ id: 'a', title: 'Cart', x: 0, y: 0, w: 100, h: 200 }, { id: 'b', title: 'Payment', x: 200, y: 0, w: 100, h: 200 }]} /></Page> } })`)
    const outline = () => placeOf(r.byTag('canvas').querySelector('.nui-canvas-outline'))
    // The titles are 16 dp high, 6 dp over their boards: 50 - 22 - 7.
    await soon(() => expect(outline()).toEqual([43, 21, 314, 236]))
    act(() => r.byTag('one').click())
    await soon(() => expect(outline()).toEqual([247, 47, 106, 206]))
  })

  it('is its label in a widget and in a List row', async () => {
    const canvas = `<Canvas testTag="canvas" label="Checkout, 2 screens" boards={[{ id: 'a', x: 0, y: 0, w: 1, h: 1 }]} />`
    await show(`
      const rows = createList({ key: 'id', items: [{ id: 1 }] })
      defineApp({ catalog: 7, widgets: { w: defineWidget({ title: 'W', icon: 'layers', sizes: ['M'], view: () => <Widget>${canvas}</Widget> }) },
        pages: { root: () => <Page><List source={rows} templates={[() => ${canvas}]} /></Page> } })`)
    expect(r.byTag('canvas').textContent).toBe('Checkout, 2 screens')
    expect(r.byTag('canvas').className).toContain('nui-label-only')
  })
})

describe('Compare, Blocks, Pin', () => {
  it('cuts the two pictures at a line that a tap and the keys move, and the script too', async () => {
    await show(`
      const [at, setAt] = createSignal(0.25)
      defineApp({ catalog: 7, pages: { root: () => <Page><Button testTag="end" text="End" onPress={() => setAt(1)} />
        <Compare testTag="compare" label="Payment" before={file('a.png')} after={file('b.png')} beforeLabel="Round 3" aspect={0.5} at={at()} pins={[{ x: 0.5, y: 0.5, n: 1 }]} /></Page> } })`)
    const slider = r.byTag('compare').querySelector('[role="slider"]') as HTMLElement
    expect(slider.getAttribute('aria-valuetext')).toBe('Round 3 25 %, now 75 %')
    expect([slider.style.width, slider.style.height]).toEqual(['400px', '800px'])
    expect(slider.querySelectorAll('img')).toHaveLength(2)
    expect(slider.querySelector('.nui-compare-over .nui-pin')).toBeNull()
    await key(slider, 'ArrowRight')
    expect(slider.getAttribute('aria-valuenow')).toBe('30')
    vi.spyOn(slider, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 400, height: 800 } as DOMRect)
    await tap(slider, [200, 10])
    expect(slider.getAttribute('aria-valuenow')).toBe('50')
    act(() => r.byTag('end').click())
    await soon(() => expect(slider.getAttribute('aria-valuenow')).toBe('100'))
  })

  it('shows a part of both, in a frame of its shape at once, and walks there, the line where it was', async () => {
    await show(`
      const [region, setRegion] = createSignal(null)
      defineApp({ catalog: 7, pages: { root: () => <Page>
        <Button testTag="part" text="Part" onPress={() => setRegion([0.5, 0.25, 0.5, 0.25])} /><Button testTag="all" text="All" onPress={() => setRegion(null)} />
        <Compare testTag="compare" label="Payment" before={file('a.png')} after={file('b.png')} region={region()} pins={[{ x: 0.5, y: 0.5, n: 1 }]} />
        <Compare testTag="side" mode="side" label="Payment" before={file('a.png')} after={file('b.png')} region={region()} />
        <Compare testTag="hold" mode="hold" label="Payment" after={file('b.png')} region={region()} /></Page> } })`)
    const pictures = (tag: string) => [...r.byTag(tag).querySelectorAll<HTMLElement>('.nui-compare-picture')]
    // The before is twice as large as the after, and of its shape.
    await soon(() => expect(pictures('compare')).toHaveLength(2))
    await act(async () => {
      for (const tag of ['compare', 'side', 'hold']) {
        for (const [i, picture] of pictures(tag).entries()) {
          const img = picture.querySelector('img') as HTMLImageElement
          const [w, h] = i === 0 && tag !== 'hold' ? [400, 800] : [200, 400]
          Object.defineProperties(img, { naturalWidth: { value: w }, naturalHeight: { value: h } })
          img.dispatchEvent(new Event('load'))
        }
      }
    })
    const compare = r.byTag('compare')
    const slider = compare.querySelector('[role="slider"]') as HTMLElement
    const frame = (el: HTMLElement) => [el.style.width, el.style.height]
    expect(frame(slider)).toEqual(['400px', '800px'])
    expect(pictures('compare').map(placeOf)).toEqual([
      [0, 0, 400, 800],
      [0, 0, 400, 800],
    ])
    await key(slider, 'ArrowRight')
    expect(compare.dataset.walks).toBeUndefined()

    act(() => r.byTag('part').click())
    await soon(() => expect(compare.dataset.walks).toBe('true'))
    expect(frame(slider)).toEqual(['400px', '400px'])
    expect(pictures('compare').map(placeOf)).toEqual([
      [-400, -400, 800, 1600],
      [-400, -400, 800, 1600],
    ])
    expect(slider.getAttribute('aria-valuenow')).toBe('55')
    for (const tag of ['side', 'hold']) {
      for (const picture of pictures(tag)) {
        const [x, y, w, h] = placeOf(picture)
        expect([x / w, y / h, h / w], tag).toEqual([-0.5, -0.25, 2])
      }
    }
    await wait(350)
    expect(compare.dataset.walks).toBeUndefined()

    act(() => r.byTag('all').click())
    await soon(() => expect(frame(slider)).toEqual(['400px', '800px']))
    expect(slider.getAttribute('aria-valuenow')).toBe('55')
  })

  it('draws both as large when only one of the two has a name', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <Compare testTag="side" mode="side" label="A" before={file('a.png')} after={file('b.png')} beforeLabel="Round 3" height={300} aspect={0.5} /></Page> } })`)
    const frames = [...r.byTag('side').querySelectorAll<HTMLElement>('.nui-compare-frame')]
    expect(frames.map((f) => f.style.height)).toEqual([frames[0]?.style.height, frames[0]?.style.height])
    expect([...r.byTag('side').querySelectorAll('figcaption')].map((c) => c.textContent)).toEqual(['Round 3', ''])
  })

  it('says that a picture cannot be shown, with Try again only when it may help', async () => {
    let down = true
    await show(
      `defineApp({ catalog: 7, pages: { root: () => <Page>
        <Compare testTag="gone" mode="side" label="A" before={file('gone.png')} />
        <Compare testTag="down" mode="hold" label="B" after={{ fn: 'test::down' }} /></Page> } })`,
      {
        calls: {
          'test::file': file,
          'test::down': (p, context) => {
            if (down) throw new HostError('unavailable', 'no')
            return file({ ...(p as object), path: 'a.png' }, context)
          },
        },
      },
    )
    expect(r.byTag('gone').textContent).toBe("Can't be shown here")
    const again = r.byTag('down').querySelector('.nui-failure-retry') as HTMLElement
    down = false
    act(() => again.click())
    await soon(() => expect(r.byTag('down').querySelectorAll('img')).toHaveLength(1))
  })

  it('draws as many blocks as there is room for, and says how many more', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <Blocks testTag="few" label="3 of 4" items={[{}, { state: 'past' }, { state: 'doing', w: 2 }, { state: 'nonsense' }]} />
      <Blocks testTag="many" label="100" items={Array.from({ length: 100 }, () => ({}))} />
      <Blocks testTag="tiles" size="tile" label="20" items={Array.from({ length: 20 }, () => ({ w: 2 }))} /></Page> } })`)
    const states = (tag: string) =>
      [...r.byTag(tag).querySelectorAll('.nui-block')].map((b) => b.getAttribute('data-state'))
    expect(states('few')).toEqual(['done', 'past', 'doing', 'done'])
    expect(r.byTag('few').textContent).toBe('')
    // 41 blocks 6 px wide and 3 apart are 366, and +59 takes the rest.
    expect(states('many')).toHaveLength(41)
    expect(r.byTag('many').textContent).toBe('+59')
    // 6 tiles of 56 px, 4 apart.
    expect(states('tiles')).toHaveLength(6)
    expect(r.byTag('tiles').textContent).toBe('+14')
  })

  it('draws a number from 1 to 999, and none for another', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      {[1, 999, 1000, 0].map((n) => <Pin testTag={'p' + n} n={n} state="waiting" />)}<Pin testTag="done" n={4} state="done" /></Page> } })`)
    expect(['p1', 'p999', 'p1000', 'p0', 'done'].map((t) => r.byTag(t).textContent)).toEqual(['1', '999', '', '', ''])
    expect(r.byTag('done').getAttribute('aria-label')).toBe('Note 4, done')
  })
})

describe('HtmlView', () => {
  it('lays a page out at its own width, scales it, and lets a handle change it until page is set again', async () => {
    await show(`
      const [page, setPage] = createSignal({ w: 624, h: 800 })
      defineApp({ catalog: 7, pages: { root: () => <Page><Button testTag="again" text="Again" onPress={() => setPage({ w: 624, h: 800 })} />
        <HtmlView testTag="page" weight={1} label="Cart" src={file('cart.html')} page={page()} resize={{ min: 320, max: 900, stops: [{ w: 390, h: 844, label: 'Phone' }] }}
          onFrame={(...a) => told('frame', ...a)} onEnd={(...a) => told('end', ...a)} onReady={() => told('ready')} /><Said /></Page> } })`)
    const frame = () => r.byTag('page').querySelector('iframe') as HTMLIFrameElement
    // 400 wide less 44 at each side: half of 624.
    expect([frame().style.width, frame().style.height, frame().style.transform]).toEqual([
      '624px',
      '800px',
      'scale(0.5)',
    ])
    await soon(() => expect(said()[0]).toBe('frame 624 800 0.5'))
    const handle = r.byTag('page').querySelector('[role="slider"]') as HTMLElement
    await key(handle, 'PageDown')
    expect(handle.getAttribute('aria-valuetext')).toBe('Phone')
    const changes = () => said().filter((s) => /^(end|frame 390)/.test(s))
    await soon(() => expect(changes().sort()).toEqual(['end 390 844', `frame 390 844 ${600 / 844}`]))
    act(() => r.byTag('again').click())
    await soon(() => expect(frame().style.width).toBe('624px'))
  })

  it('is never narrower nor wider than a page may be, whatever the script allows', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <HtmlView testTag="page" weight={1} label="Cart" src={file('cart.html')} page={{ w: 390 }} resize={{ min: 1, max: 9999 }} onEnd={(w) => told(w)} /><Said /></Page> } })`)
    await soon(() => expect(r.byTag('page').querySelector('[role="slider"]')).not.toBeNull())
    for (const name of ['Home', 'End']) await key(r.byTag('page').querySelector('[role="slider"]') as Element, name)
    await soon(() => expect(said()).toEqual([catalog.limits.minPageWidth, catalog.limits.maxPageWidth].map(String)))
  })

  it('says why a page cannot be shown', async () => {
    await show(`defineApp({ catalog: 7, pages: { root: () => <Page>
      <HtmlView testTag="page" label="Cart" src={file('a.png')} onError={(m) => told(m)} /><Said /></Page> } })`)
    await soon(() => expect(said()).toEqual(["unsupported: image/png can't be shown"]))
    expect(r.byTag('page').textContent).toBe("Can't be shown here")
  })

  it('is its label, and reads no file, when the host doesn’t say its pages are its own', async () => {
    await show(
      `defineApp({ catalog: 7, pages: { root: () => <Page>
        <HtmlView testTag="given" label="A report" html="<p>Hi</p>" onReady={() => told('ready')} />
        <HtmlView testTag="read" label="Cart" src={file('cart.html')} cover={file('a.png')} onReady={() => told('ready')} /><Said /></Page> } })`,
      { ownPages: undefined },
    )
    await wait(50)
    expect(r.container.querySelector('iframe')).toBeNull()
    expect([r.byTag('given').textContent, r.byTag('read').textContent]).toEqual(['A report', 'Cart'])
    expect(asked).toEqual([])
    expect(said()).toEqual([])
    expect(kept()).toHaveLength(1)
  })

  it('is its page in a still only when the still is told that its pages are its own', () => {
    const tree = { type: 'HtmlView', id: 1, props: { label: 'A report', html: '<p>Hi</p>' } }
    const container = document.createElement('div')
    const root = createRoot(container)
    act(() => root.render(<NativeUiStill tree={tree} />))
    expect(container.querySelector('iframe')).toBeNull()
    expect(container.textContent).toBe('A report')
    act(() => root.render(<NativeUiStill tree={tree} ownPages />))
    expect(container.querySelector('iframe')?.title).toBe('A report')
    act(() => root.unmount())
  })
})

describe('files that go out', () => {
  const OUT = `
    const does = (tag, ask) => <Button testTag={tag} text={tag} onPress={() => ask().then((v) => told(tag, JSON.stringify(v ?? null)), (e) => told(tag, e.code))} />
    const two = () => { iii.clipboard.writeFile(file('a.png'), 'image').catch((e) => told('first', e.code)); return iii.clipboard.writeText('Pay') }
    defineApp({ catalog: 7,
      widgets: { w: defineWidget({ title: 'W', icon: 'copy', sizes: ['M'], view: () => <Widget>{does('copy', () => iii.clipboard.writeFile(file('a.png'), 'image'))}<Said /></Widget> }) },
      pages: { root: () => <Page>
        {does('image', () => iii.clipboard.writeFile(file('a.png'), 'image'))}{does('text', () => iii.clipboard.writeFile(file('cart.html'), 'text'))}
        {does('wrong', () => iii.clipboard.writeFile(file('cart.html'), 'image'))}{does('gone', () => iii.share({ file: file('gone.png'), filename: 'a.png' }))}
        {does('save', () => iii.saveFile({ file: file('a.png'), filename: 'Payment.png' }))}{does('two', two)}<Said /></Page> } })`

  it('copies, shares and saves a file of the worker, or says why not', async () => {
    const write = vi.fn(async () => {})
    const writeText = vi.fn(async () => {})
    vi.stubGlobal('navigator', { ...navigator, clipboard: { write, writeText } })
    vi.stubGlobal(
      'ClipboardItem',
      class ClipboardItem {
        constructor(readonly items: Record<string, Blob>) {}
      },
    )
    await show(OUT)
    for (const tag of ['image', 'text', 'wrong', 'gone', 'save', 'two']) {
      act(() => r.byTag(tag).click())
      await soon(() => expect(said().at(-1)).toMatch(new RegExp(tag === 'two' ? '^first' : `^${tag}`)))
    }
    expect(said()).toEqual([
      ...['image null', 'text null', 'wrong unsupported', 'gone not_found'],
      ...['save {"path":"Downloads/Payment.png"}', 'two null', 'first cancelled'],
    ])
    expect(write).toHaveBeenCalledTimes(1)
    expect(writeText.mock.calls.map(([text]: unknown[]) => String(text).slice(0, 15))).toEqual([
      '<!doctype html>',
      'Pay',
    ])
  })

  const DOES = `
    const raw = (method, args) => globalThis.__iiiui_request(method, args)
    const does = (tag, ask) => <Button testTag={tag} text={tag} onPress={() => ask().then(() => told(tag), (e) => told(tag, e.code))} />
    const a = { file: file('a.png'), filename: 'a.png' }
    const bytes = { data: 'aGk=', mime: 'text/plain', filename: 'hi.txt' }`
  const outcomes = async (tags: string[]) => {
    for (const [i, tag] of tags.entries()) {
      act(() => r.byTag(tag).click())
      await soon(() => expect(said()).toHaveLength(i + 1))
    }
    return said()
  }
  const refusal = (name: string) => vi.fn(async () => Promise.reject(new DOMException('no', name)))

  it('is forbidden from a widget', async () => {
    await show(
      `${DOES}
      defineApp({ catalog: 7, widgets: { w: defineWidget({ title: 'W', icon: 'copy', sizes: ['M'], view: () => <Widget>
        {does('copy', () => iii.clipboard.writeFile(a.file, 'image'))}{does('share', () => iii.share(a))}{does('save', () => iii.saveFile(a))}<Said /></Widget> }) },
        pages: { root: () => <Page /> } })`,
      { widget: { id: 'w' } },
    )
    expect(await outcomes(['copy', 'share', 'save'])).toEqual(['copy forbidden', 'share forbidden', 'save forbidden'])
  })

  const ANSWERS = `${DOES}
    defineApp({ catalog: 7, pages: { root: () => <Page>
      {does('words', () => iii.clipboard.writeText('Pay'))}{does('picture', () => iii.clipboard.writeFile(a.file, 'image'))}
      {does('html', () => iii.clipboard.writeFile(file('cart.html'), 'text'))}
      {does('say', () => iii.share({ text: 'Pay' }))}{does('send', () => iii.share(a))}{does('bytes', () => iii.share(bytes))}<Said /></Page> } })`
  const TAGS = ['words', 'picture', 'html', 'say', 'send', 'bytes']
  class Item {
    constructor(readonly items: Record<string, Blob>) {}
  }

  it.each<[string, object, string]>([
    ['refuses', { clipboard: 'NotAllowedError', share: 'NotAllowedError' }, 'denied'],
    ['has none of it', {}, 'unsupported'],
  ])('is not said to be there when the browser %s', async (_, given, code) => {
    const { clipboard, share } = given as { clipboard?: string; share?: string }
    const no = refusal(clipboard ?? '')
    vi.stubGlobal('ClipboardItem', Item)
    vi.stubGlobal('navigator', {
      clipboard: clipboard && { write: no, writeText: no },
      share: share && refusal(share),
      canShare: share && (() => true),
    })
    await show(ANSWERS)
    expect(await outcomes(TAGS)).toEqual(TAGS.map((tag) => `${tag} ${code}`))
  })

  it('is cancelled when the person closes the share sheet, unsupported when it takes no such file', async () => {
    vi.stubGlobal('navigator', { share: refusal('AbortError'), canShare: () => true })
    await show(ANSWERS)
    const tags = ['say', 'send', 'bytes']
    expect(await outcomes(tags)).toEqual(tags.map((tag) => `${tag} cancelled`))
    r.unmount()
    const share = vi.fn(async () => {})
    vi.stubGlobal('navigator', { share, canShare: () => false })
    await show(ANSWERS)
    expect(await outcomes(tags)).toEqual(['say', 'send unsupported', 'bytes unsupported'])
    expect(share).toHaveBeenCalledTimes(1)
  })

  /** Requests without the SDK's own checks: what this host answers then. */
  const rawVm: typeof createInlineVm = (bundle, ...rest) =>
    createInlineVm(`globalThis.__IIIUI_TEST_RAW__ = true;${bundle}`, ...rest)

  it('is invalid with nothing to share, save or copy, and with bytes that are none; empty words are some', async () => {
    const share = vi.fn(async (_: ShareData) => {})
    vi.stubGlobal('navigator', { clipboard: { writeText: async () => {} }, share, canShare: () => true })
    await show(
      `${DOES}
      defineApp({ catalog: 7, pages: { root: () => <Page>
        {does('share', () => raw(32, {}))}{does('save', () => raw(33, { filename: 'a.png' }))}{does('copy', () => raw(30, {}))}
        {does('both', () => raw(32, { ...a, data: 'aGk=' }))}{does('nameless', () => raw(33, { file: a.file }))}
        {does('garbled', () => iii.saveFile({ ...bytes, data: '%' }))}{does('garbled2', () => iii.share({ ...bytes, data: '%' }))}
        {does('empty', () => iii.share({ text: '' }))}{does('none', () => iii.saveFile({ ...bytes, data: '' }))}<Said /></Page> } })`,
      { vm: rawVm },
    )
    const wrong = ['share', 'save', 'copy', 'both', 'nameless', 'garbled', 'garbled2']
    expect(await outcomes([...wrong, 'empty', 'none'])).toEqual([
      ...wrong.map((tag) => `${tag} invalid`),
      'empty',
      'none',
    ])
    expect(share.mock.calls).toEqual([[{ text: '', title: undefined }]])
  })

  describe('needs a touch of the last minute', () => {
    let late = 0
    beforeEach(() => {
      late = 0
      const now = Date.now
      vi.spyOn(Date, 'now').mockImplementation(() => now() + late)
      vi.stubGlobal('ClipboardItem', Item)
      vi.stubGlobal('navigator', {
        clipboard: { write: async () => {}, writeText: async () => {} },
        share: async () => {},
        canShare: () => true,
      })
    })
    const ALL = `const all = async () => { for (const [name, ask] of [['copy', () => iii.clipboard.writeFile(a.file, 'image')], ['share', () => iii.share(a)], ['save', () => iii.saveFile(a)], ['bytes', () => iii.saveFile(bytes)]])
      await ask().then(() => told(name), (e) => told(name, e.code)) }`
    const FORBIDDEN = ['copy forbidden', 'share forbidden', 'save forbidden', 'bytes']
    const FINE = ['copy', 'share', 'save', 'bytes']

    it('long enough to draw it first, and no longer; none for bytes', async () => {
      let drawn = () => {}
      const draw = () => new Promise<Json>((done) => (drawn = () => done(null)))
      await show(
        `${DOES}
        ${ALL}
        defineApp({ catalog: 7, pages: { root: () => <Page><Button testTag="go" text="Go" onPress={() => void iii.call('test::draw').then(all)} /><Said /></Page> } })`,
        { calls: { 'test::file': file, 'test::draw': draw } },
      )
      for (const [ms, says] of [
        [59_000, FINE],
        [60_500, FORBIDDEN],
      ] as const) {
        const before = said().length
        act(() => r.byTag('go').click())
        await r.settle()
        late += ms
        drawn()
        await soon(() => expect(said().slice(before)).toEqual(says))
      }
    })

    it('or a yes, an item of a menu, a toast’s button; a no and what the person types are none', async () => {
      let ask = (_: Json) => {}
      await show(
        `${DOES}
        ${ALL}
        const asks = {
          yes: () => iii.ui.confirm({ title: 'Copy?', confirm: 'Yes' }),
          no: () => iii.ui.confirm({ title: 'Copy?', confirm: 'Yes' }),
          item: () => iii.ui.actionMenu(null, { actions: [{ label: 'Item' }] }),
          button: () => iii.ui.toast('Drawn', { action: 'Copy' }),
        }
        const Asks = () => {
          iii.on('test::ask', {}, (what) => void asks[what]().then(all))
          return <Page><TextField testTag="field" value="" onChange={() => void all()} /><Said /></Page>
        }
        defineApp({ catalog: 7, pages: { root: Asks } })`,
        {
          observers: {
            'test::ask': (emit) => {
              ask = emit
            },
          },
        },
        ', TextField',
      )
      for (const [what, button, says] of [
        ['no', '.nui-dialog [data-kind="secondary"]', FORBIDDEN],
        ['yes', '.nui-dialog [data-kind="primary"]', FINE],
        ['item', '.nui-menu-item', FINE],
        ['button', '.nui-toast-action', FINE],
      ] as const) {
        const before = said().length
        act(() => ask(what))
        await soon(() => expect(document.querySelector(button)).not.toBeNull())
        act(() => (document.querySelector(button) as HTMLElement).click())
        await soon(() => expect(said().slice(before)).toEqual(says))
        late += 100_000
      }
      const before = said().length
      const field = r.byTag('field').querySelector('input') as HTMLInputElement
      act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(field, 'Pay')
        field.dispatchEvent(new Event('input', { bubbles: true }))
      })
      await soon(() => expect(said().slice(before)).toEqual(FORBIDDEN))
    })
  })
})

describe('what this host does not draw', () => {
  it('is some of what catalogue 5 added, Video, what the messages of the Chat are made of, and faces of files', () => {
    const missing = [...typesByName.keys()].filter((name) => !ALL_COMPONENTS[name])
    const messages = ['Band', 'Crew', 'Head', 'Message', 'Places']
    const files = ['FileFace', 'FileView', 'Mosaic']
    expect(missing.sort()).toEqual(
      [...messages, ...files, 'DataGrid', 'Dial', 'Diff', 'Flow', 'TimePicker', 'Treemap', 'ValueView', 'Video'].sort(),
    )
  })

  it('says so in its place, and logs a prop that a type got later', async () => {
    r = await renderApp(
      app(
        `defineApp({ catalog: 7, pages: { root: () => <Page><TimePicker testTag="time" value="09:00" /><Divider now /></Page> } })`,
        ', Divider, TimePicker',
      ),
    )
    expect(r.byTag('time').textContent).toBe('TimePicker: only in the iii app')
    expect(r.host.logs.map((l) => l.text)).toContain(
      'Divider.now is not drawn in the browser preview: the iii app draws it',
    )
  })
})
