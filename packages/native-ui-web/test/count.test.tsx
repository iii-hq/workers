// @vitest-environment jsdom
/** Countdown and Slider (src/render/count.tsx), and the clock of a preview that lives at another moment. */
import { act } from 'react'
import { afterEach, describe, expect, it } from 'vitest'
import { countdownDigits, countdownWords } from '../src/render/count'
import { type Rendered, renderApp } from './render-helpers'

let r: Rendered | null = null

afterEach(() => {
  r?.unmount()
  r = null
})

const app = async (names: string, body: string, options: Parameters<typeof renderApp>[1] = {}): Promise<Rendered> => {
  r = await renderApp(`import { defineApp, ${names} } from '@iii-dev/native-ui'\n${body}`, options)
  return r
}
const wait = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)))
const key = (el: Element, name: string) =>
  act(() => {
    el.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true }))
  })

describe('Countdown', () => {
  it('writes the time left as digits and in words', () => {
    expect([12, 192, 3753, 190_000].map((s) => countdownDigits(s, 'en-US'))).toEqual([
      '00:12',
      '03:12',
      '1:02:33',
      '2d 4h',
    ])
    expect([12, 1980, 5580, 280_000].map((s) => countdownWords(s, 'en-US'))).toEqual([
      'in 12 sec.',
      'in 33 min.',
      'in 1 hr. 33 m',
      'in 3 days',
    ])
    expect(countdownWords(0, 'en-US')).toBe('now')
  })

  it('says once that it ended, and not for a moment that had passed', async () => {
    const view = await app(
      'Column, Countdown, createSignal, Text',
      `const soon = Date.now() + 1100
      defineApp({ catalog: 5, pages: { root: () => {
        const [ends, setEnds] = createSignal('')
        return (
          <Column>
            <Countdown until={soon} onEnd={() => setEnds(ends() + 'soon ')} />
            <Countdown until={soon - 60000} onEnd={() => setEnds(ends() + 'past ')} />
            <Text testTag="ends">{ends()}</Text>
          </Column>
        )
      } } })`,
    )
    await wait(2300)
    await view.settle()
    expect(view.byTag('ends').textContent).toBe('soon ')
  })
})

describe('Slider', () => {
  const BODY = `defineApp({ catalog: 5, pages: { root: () => {
    const [value, setValue] = createSignal(40)
    const [last, setLast] = createSignal(0)
    return (
      <Column>
        <Slider testTag="slider" value={value()} min={0} max={100} step={10} label="Rate" onChange={setValue} onCommit={setLast} />
        <Text testTag="said">{value() + ', ' + last()}</Text>
      </Column>
    )
  } } })`

  it('is a slider that the arrows, Home and End move by its step', async () => {
    const view = await app('Column, createSignal, Slider, Text', BODY)
    const slider =
      view.byTag('slider').closest('[role="slider"]') ?? view.byTag('slider').querySelector('[role="slider"]')
    expect(slider?.getAttribute('aria-valuenow')).toBe('40')
    key(slider as Element, 'ArrowRight')
    await wait(60)
    expect(view.byTag('said').textContent).toBe('50, 50')
    key(slider as Element, 'End')
    await wait(60)
    expect(view.byTag('said').textContent).toBe('100, 100')
    expect(slider?.getAttribute('aria-valuenow')).toBe('100')
  })
})

describe('a preview at another moment', () => {
  it('gives the script and the host the same clock, and lets it run', async () => {
    const at = Date.UTC(2026, 2, 3, 9, 30)
    const view = await app(
      'Column, Text, Timestamp',
      `const at = Date.now()
      defineApp({ pages: { root: () => (
        <Column>
          <Text testTag="year">{new Date().toISOString().slice(0, 13)}</Text>
          <Text testTag="made">{String(Date.UTC(2020, 0, 1)) + ' ' + new Date(0).getTime()}</Text>
          <Timestamp testTag="ago" at={at - 5 * 60000} style="relative" />
        </Column>
      ) } })`,
      { now: at },
    )
    expect(view.byTag('year').textContent).toBe('2026-03-03T09')
    expect(view.byTag('made').textContent).toBe(`${Date.UTC(2020, 0, 1)} 0`)
    expect(view.byTag('ago').textContent).toMatch(/5 min/)
    expect(view.host.clock() - at).toBeGreaterThanOrEqual(0)
    expect(view.host.clock() - at).toBeLessThan(60_000)
  })
})
