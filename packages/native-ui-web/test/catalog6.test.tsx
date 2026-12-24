// @vitest-environment jsdom
/** What of catalogue 6 the browser draws beside HtmlView: a file's picture, a Text's size, snap, keys, a held button. */
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { type CallHandler, HostError } from '../src/host'
import { keysText } from '../src/render/keys'
import { type Rendered, renderApp } from './render-helpers'

let r: Rendered
afterEach(() => {
  r?.unmount()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const PICTURE = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='
const file: CallHandler = (payload) => {
  const { path, offset, length } = payload as { path: string; offset: number; length: number }
  if (path !== 'a.png') throw new HostError('not_found', `There is no ${path}`)
  const bytes = Buffer.from(PICTURE, 'base64')
  return {
    data: bytes.subarray(offset, offset + length).toString('base64'),
    size: bytes.length,
    mime: 'image/png',
  }
}
const show = async (page: string, options: Parameters<typeof renderApp>[1] = {}, before = '') => {
  r = await renderApp(
    `import { Button, Card, Column, createEffect, createSignal, defineApp, IconButton, iii, Image, Page, Scroll, Text } from '@iii-dev/native-ui'
    const file = (path) => ({ fn: 'test::file', payload: { path } })
    const [said, say] = createSignal([])
    const told = (...args) => say((all) => [...all, args.join(' ')])
    const Said = () => <Text testTag="said">{said().join(' | ')}</Text>
    ${before}
    defineApp({ catalog: 7, pages: { root: () => <Page>${page}<Said /></Page> } })`,
    { calls: { 'test::file': file }, ...options },
  )
  return r
}
const said = () => r.byTag('said').textContent?.split(' | ').filter(Boolean) ?? []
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
const logs = () => r.host.logs.map((l) => l.text).filter((text) => text.includes('browser preview'))

describe('an Image of the worker’s file', () => {
  it('takes its room, then shows it, held at its top', async () => {
    let come = () => {}
    const waits = new Promise<void>((done) => {
      come = done
    })
    await show(
      `<Image testTag="top" file={file('a.png')} width={26} height={52} fit="cover" anchor="top" />
      <Image testTag="middle" file={file('a.png')} width={26} aspect={0.5} fit="cover" />
      <Image testTag="whole" file={file('a.png')} anchor="top" />`,
      { calls: { 'test::file': async (p, c) => waits.then(() => file(p, c)) } },
    )
    expect(r.byTag('top').tagName).toBe('SPAN')
    expect(r.byTag('top').dataset.waits).toBe('true')
    expect(r.byTag('middle').style.aspectRatio).toBe('0.5 / 1')
    come()
    await soon(() => expect(r.byTag('top').tagName).toBe('IMG'))
    expect(r.byTag('top').getAttribute('src')).toBe(`data:image/png;base64,${PICTURE}`)
    expect(['top', 'middle', 'whole'].map((tag) => r.byTag(tag).style.objectPosition)).toEqual(['top', '', ''])
    expect(logs()).toEqual([])
  })

  it('says why it can’t be shown; one with src keeps that', async () => {
    const src = `data:image/png;base64,${PICTURE}`
    await show(`<Image testTag="gone" file={file('gone.png')} width={200} height={100} onError={(m) => told('gone', m)} />
      <Image testTag="kept" src="${src}" file={file('gone.png')} width={200} height={100} onError={(m) => told('kept', m)} />`)
    const why = 'not_found: There is no gone.png'
    await soon(() => expect(said().sort()).toEqual([`gone ${why}`, `kept ${why}`]))
    expect(r.byTag('gone').textContent).toBe("Can't be shown here")
    expect(r.byTag('kept').getAttribute('src')).toBe(src)
  })

  it('keeps the picture it has until the new one is there, or shows the src that came with it', async () => {
    const other = 'data:image/webp;base64,UklGRg=='
    let come = () => {}
    const waits = new Promise<void>((done) => {
      come = done
    })
    const calls = {
      'test::file': async (p: unknown, c: unknown) => {
        const { v } = p as { v: number }
        if (v === 2) await waits
        return (file as (p: unknown, c: unknown) => unknown)(p, c)
      },
    }
    await show(
      `<Button testTag="next" text="Next" onPress={() => setV(2)} />
      <Image testTag="alone" file={{ fn: 'test::file', payload: { path: 'a.png', v: v() } }} />
      <Image testTag="small" src={v() === 2 ? '${other}' : undefined} file={{ fn: 'test::file', payload: { path: 'a.png', v: v() } }} />`,
      { calls: calls as never },
      'const [v, setV] = createSignal(1)',
    )
    const src = (tag: string) => r.byTag(tag).getAttribute('src')
    const whole = `data:image/png;base64,${PICTURE}`
    await soon(() => expect([src('alone'), src('small')]).toEqual([whole, whole]))
    act(() => r.byTag('next').click())
    await soon(() => expect([src('alone'), src('small')]).toEqual([whole, other]))
    come()
    await soon(() => expect([src('alone'), src('small')]).toEqual([whole, whole]))
  })
})

describe('a Text', () => {
  it('has the size it is given, with the line of its role until 32', async () => {
    await show(`<Text testTag="small" role="title" size={22}>Checkout</Text><Text testTag="large" role="title" size={48}>4</Text>
      <Text testTag="huge" size={400}>4</Text><Text testTag="none" role="title">4</Text>`)
    const of = (tag: string) => {
      const { fontSize, lineHeight, letterSpacing } = r.byTag(tag).style
      return [fontSize, Number(Number(lineHeight).toFixed(3)), letterSpacing]
    }
    expect(of('small')).toEqual(['22px', 1.333, ''])
    expect(of('large')).toEqual(['48px', 1.1, '-0.02em'])
    expect(of('huge')).toEqual(['120px', 1.1, '-0.02em'])
    expect(of('none')).toEqual(['', 0, ''])
    expect(logs()).toEqual([])
  })

  it('has the weight of its role on a page with no styles of its own', () => {
    const dir = join(import.meta.dirname, '../src/render')
    const css = readdirSync(dir)
      .filter((name) => name.endsWith('.css'))
      .map((name) => readFileSync(join(dir, name), 'utf8'))
      .join('\n')
    const used = new Set([...css.matchAll(/var\((--font-weight-[a-z]+)\)/g)].map(([, name]) => name))
    expect(used.size).toBeGreaterThanOrEqual(3)
    for (const name of used) expect(css, name).toMatch(new RegExp(`${name}: \\d00;`))
  })
})

describe('the keys of a Button', () => {
  it('are written as the system does', () => {
    const written = (keys: string) => [keysText(keys, true), keysText(keys, false)]
    expect(written('p')).toEqual(['P', 'P'])
    expect(written('shift+c')).toEqual(['⇧C', 'Shift+C'])
    expect(written('mod+enter')).toEqual(['⌘↩', 'Ctrl+Enter'])
    expect(written('shift+mod+arrowup')).toEqual(['⇧⌘↑', 'Ctrl+Shift+↑'])
    for (const none of ['', 'escape', 'P', 'ctrl+p', 'mod+mod+p', 'mod+'])
      expect(written(none), none).toEqual([null, null])
  })

  it('are drawn on a computer alone', async () => {
    const page = `<Button testTag="play" keys="p" onPress={() => {}}>Play</Button>`
    await show(page, { env: { windowClass: 'wide' } })
    expect(r.byTag('play').textContent).toBe('PlayP')
    expect(r.byTag('play').querySelector('.nui-button-keys')?.getAttribute('aria-hidden')).toBe('true')
    r.unmount()
    await show(page, { env: { windowClass: 'wide', platform: 'android' } })
    expect(r.byTag('play').textContent).toBe('Play')
    r.unmount()
    await show(page)
    expect(r.byTag('play').textContent).toBe('Play')
    expect(logs()).toEqual([])
  })
})

describe('a held button', () => {
  const BUTTON = `<Button testTag="talk" text="Talk" onPress={() => told('press')} onLongPress={() => told('long')} onHold={(phase) => told(phase)} />`
  const wait = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)))
  const point = (type: string, x = 5) =>
    act(async () => {
      const e = new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: 5, button: 0 })
      r.byTag('talk').dispatchEvent(e)
    })
  const key = (type: string, key: string) =>
    act(async () => {
      r.byTag('talk').dispatchEvent(new KeyboardEvent(type, { key, bubbles: true, cancelable: true }))
    })
  const sized = () =>
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 44))

  it('says start after 250 ms, and what the finger does; the touch is no press', async () => {
    sized()
    await show(BUTTON)
    await point('pointerdown')
    await wait(150)
    expect(r.byTag('talk').dataset.held).toBeUndefined()
    await wait(250)
    expect(r.byTag('talk').dataset.held).toBe('true')
    // From the right edge, at 100: 95 is near, 96 is out; 73 is still out, 72 is back.
    for (const x of [195, 196, 173, 172]) await point('pointermove', x)
    await point('pointerup')
    await point('click')
    await soon(() => expect(said()).toEqual(['start', 'out', 'back', 'release']))
    expect(r.byTag('talk').dataset.held).toBeUndefined()
  })

  it('is cancelled when it is let go away from it, or taken away', async () => {
    sized()
    await show(BUTTON)
    await point('pointerdown')
    await wait(320)
    await point('pointermove', 400)
    await point('pointerup', 400)
    await point('pointerdown')
    await wait(320)
    await point('pointercancel')
    await soon(() => expect(said()).toEqual(['start', 'out', 'cancel', 'start', 'cancel']))
  })

  it('is a press when it is short, by touch and by key; a right click is a long press', async () => {
    await show(BUTTON)
    await point('pointerdown')
    await point('pointerup')
    await point('click')
    await key('keydown', 'Enter')
    await key('keyup', 'Enter')
    await point('contextmenu')
    await wait(300)
    await soon(() => expect(said()).toEqual(['press', 'press', 'long']))
  })

  it('is held by a key, and Escape cancels', async () => {
    await show(BUTTON)
    await key('keydown', ' ')
    await wait(320)
    await key('keyup', ' ')
    await key('keydown', 'Enter')
    await wait(320)
    await key('keydown', 'Escape')
    await key('keyup', 'Enter')
    await soon(() => expect(said()).toEqual(['start', 'release', 'start', 'cancel']))
  })

  it('does nothing for a key let go on it that was pressed elsewhere, or for a short one given up', async () => {
    await show(BUTTON)
    await key('keyup', 'Enter')
    await key('keydown', 'Enter')
    await key('keydown', 'Escape')
    await key('keyup', 'Enter')
    await wait(300)
    expect(said()).toEqual([])
  })

  it('is let go when it goes, and its touch with it', async () => {
    vi.stubGlobal('navigator', { clipboard: { writeText: async () => {} } })
    await show(
      `{on() ? <Button testTag="talk" text="Talk" onHold={(phase) => { told(phase); if (phase === 'start') setTimeout(() => setOn(false), 50) }} /> : null}`,
      {},
      `const [on, setOn] = createSignal(true)
      createEffect(() => { if (!on()) setTimeout(() => iii.clipboard.writeFile(file('a.png'), 'text').catch((e) => told(e.code)), 50) })`,
    )
    await point('pointerdown')
    await wait(500)
    await soon(() => expect(said()).toEqual(['start', 'cancel', 'forbidden']))
  })

  it('is a touch while it lasts, for a file that goes out', async () => {
    vi.stubGlobal('navigator', { clipboard: { writeText: async () => {} } })
    await show(
      `<Button testTag="talk" text="Talk" onHold={(phase) => void iii.clipboard.writeFile(file('a.png'), 'text').catch((e) => told(phase, e.code))} />`,
    )
    await point('pointerdown')
    await wait(320)
    // The touch was there: what fails is the picture, which is no text.
    await soon(() => expect(said()).toEqual(['start unsupported']))
    await point('pointerup')
    await soon(() => expect(said()).toEqual(['start unsupported', 'release forbidden']))
  })
})

describe('a Scroll that snaps', () => {
  /** Four children of 100 in a row 250 wide: the last two can only rest at the end, 150 in. */
  const laidOut = () => {
    let left = 0
    const is = (el: Element, name: string) => el.classList.contains(name)
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(250)
    vi.spyOn(Element.prototype, 'clientWidth', 'get').mockReturnValue(250)
    vi.spyOn(Element.prototype, 'scrollWidth', 'get').mockReturnValue(400)
    vi.spyOn(Element.prototype, 'scrollLeft', 'get').mockImplementation(() => left)
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      const parent = this.parentElement
      if (!parent || !is(parent, 'nui-snaps')) return new DOMRect(0, 0, 250, 50)
      return new DOMRect([...parent.children].indexOf(this) * 100 - left, 0, 100, 50)
    })
    const sent: ScrollToOptions[] = []
    const move = (el: Element, to: number) => {
      left = to
      el.dispatchEvent(new Event('scroll'))
    }
    Element.prototype.scrollTo = function (this: Element, to?: unknown) {
      sent.push(to as ScrollToOptions)
      move(this, (to as ScrollToOptions).left ?? 0)
    } as Element['scrollTo']
    return { sent, move }
  }
  const ROW = `<Button testTag="go" text="Go" onPress={() => setAt(3)} />
    <Scroll testTag="row" axis="horizontal" snap="start" at={at()} onSelect={(i) => told(i)}>{[0, 1, 2, 3].map(() => <Card width={100} />)}</Scroll>`
  const wait = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)))

  it('goes where at asks, at once the first time, and says only where the person left it', async () => {
    const { sent, move } = laidOut()
    await show(ROW, {}, 'const [at, setAt] = createSignal(1)')
    const row = r.byTag('row').querySelector('.nui-snaps') as HTMLElement
    expect(row.style.scrollSnapType).toBe('x mandatory')
    expect(row.style.getPropertyValue('--nui-snap')).toBe('start')
    expect(sent).toEqual([{ left: 100, behavior: 'instant' }])
    await wait(200)
    act(() => r.byTag('go').click())
    await soon(() => expect(sent.at(-1)).toEqual({ left: 150, behavior: 'smooth' }))
    await wait(200)
    expect(said()).toEqual([])
    // The person goes back to the first, then a little on: it comes to rest there again.
    for (const to of [0, 20]) {
      row.dispatchEvent(new Event('wheel'))
      act(() => move(row, to))
      await wait(200)
    }
    await soon(() => expect(said()).toEqual(['0']))
    // To the end: the last of those that rest there.
    row.dispatchEvent(new Event('wheel'))
    act(() => move(row, 150))
    await wait(200)
    await soon(() => expect(said()).toEqual(['0', '3']))
    expect(logs()).toEqual([])
  })

  it('waits for the finger to let go before it goes where at asks', async () => {
    const { sent } = laidOut()
    await show(ROW, {}, 'const [at, setAt] = createSignal(0)')
    const row = r.byTag('row').querySelector('.nui-snaps') as HTMLElement
    const touch = (type: string, touches: number) => {
      const e = new Event(type)
      Object.defineProperty(e, 'touches', { value: { length: touches } })
      act(() => void row.dispatchEvent(e))
    }
    touch('touchstart', 1)
    act(() => r.byTag('go').click())
    await wait(100)
    expect(sent.map((s) => s.left)).toEqual([0])
    touch('touchend', 0)
    expect(sent.map((s) => s.left)).toEqual([0, 150])
  })

  it('has a button at each side that has more, for the pointer', async () => {
    const { move } = laidOut()
    await show(ROW, {}, 'const [at, setAt] = createSignal(null)')
    const ways = () => [...r.byTag('row').querySelectorAll<HTMLElement>('.nui-snap-more')].map((b) => b.dataset.way)
    expect(ways()).toEqual(['on'])
    act(() => (r.byTag('row').querySelector('[data-way="on"]') as HTMLElement).click())
    await wait(200)
    await soon(() => expect(said()).toEqual(['1']))
    expect(ways()).toEqual(['back', 'on'])
    act(() => move(r.byTag('row').querySelector('.nui-snaps') as HTMLElement, 150))
    expect(ways()).toEqual(['back'])
  })
})
