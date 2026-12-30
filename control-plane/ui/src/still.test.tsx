// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Hand, HAND_MS, useHand, useInPlace, useLeaving } from './still'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

type Row = { id: string; cpu: number }
const row = (id: string, cpu: number): Row => ({ id, cpu })
let root: Root
let box: HTMLElement
let left: string[]

function List({ rows, asked, last }: { rows: Row[]; asked?: string; last?: boolean }) {
  const sorted = [...rows].sort((a, b) => b.cpu - a.cpu)
  const shown = useInPlace(sorted, { id: (r) => r.id, left: (r) => (r.id === 'gone' ? null : { ...r, cpu: -1 }), asked, last })
  const after = useLeaving()
  return (
    <ul>
      {shown.map((r) => (
        <li key={r.id} onDoubleClick={() => after(100, () => left.push(r.id))}>{`${r.id} ${r.cpu < 0 ? 'ended' : r.cpu}`}</li>
      ))}
    </ul>
  )
}
function Page(props: Parameters<typeof List>[0] & { round?: number }) {
  const { ref, on } = useHand()
  return (
    <div id="page" ref={ref}>
      <Hand.Provider value={{ on, round: props.round ?? 0, show: () => undefined }}>
        <List {...props} />
      </Hand.Provider>
    </div>
  )
}
const draw = (props: Parameters<typeof Page>[0]) => act(() => root.render(<Page {...props} />))
const says = () => [...box.querySelectorAll('li')].map((li) => li.textContent)
const sign = (type: string, pointerType = 'mouse') => act(() => void box.querySelector(type === 'pointerleave' ? '#page' : 'li')?.dispatchEvent(Object.assign(new Event(type, { bubbles: type !== 'pointerleave' }), { pointerType })))
const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms))

beforeEach(() => {
  vi.useFakeTimers()
  left = []
  box = document.createElement('div')
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
})

const before = [row('sh', 9), row('images', 5)]
const after = [row('images', 12), row('sh', 8), row('new', 20)]

it('under the pointer no row changes place, comes or leaves, and each says what it is now (D-136)', () => {
  draw({ rows: before })
  sign('pointermove')
  draw({ rows: after })
  expect(says()).toEqual(['sh 8', 'images 12'])
  draw({ rows: [row('images', 12)] })
  expect(says()).toEqual(['sh ended', 'images 12'])
  sign('pointerleave')
  expect(says()).toEqual(['images 12'])
})

it('without a hand the list follows', () => {
  draw({ rows: before })
  draw({ rows: after })
  expect(says()).toEqual(['new 20', 'images 12', 'sh 8'])
})

it.each(['pointerdown', 'keydown'])('a touch or a key (%s) holds it for a while, and the finger that lifts does not end it', (type) => {
  draw({ rows: before })
  sign(type, 'touch')
  sign('pointerleave', 'touch')
  draw({ rows: after })
  wait(HAND_MS - 1)
  expect(says()).toEqual(['sh 8', 'images 12'])
  wait(1)
  expect(says()).toEqual(['new 20', 'images 12', 'sh 8'])
})

it('each sign starts the wait again', () => {
  draw({ rows: before })
  sign('pointermove')
  wait(HAND_MS - 1000)
  sign('pointermove')
  draw({ rows: after })
  wait(2000)
  expect(says()).toEqual(['sh 8', 'images 12'])
  wait(HAND_MS)
  expect(says()).toEqual(['new 20', 'images 12', 'sh 8'])
})

it('what the person asks for is answered under the hand: another sort, or what is new', () => {
  draw({ rows: before, asked: 'cpu' })
  sign('pointermove')
  draw({ rows: after, asked: 'memory' })
  expect(says()).toEqual(['new 20', 'images 12', 'sh 8'])
  draw({ rows: before, asked: 'memory' })
  draw({ rows: before, asked: 'memory', round: 1 })
  expect(says()).toEqual(['sh 9', 'images 5'])
})

it('where nothing is under the list, what comes goes to its end', () => {
  draw({ rows: before, last: true })
  sign('pointermove')
  draw({ rows: after, last: true })
  expect(says()).toEqual(['sh 8', 'images 12', 'new 20'])
})

it('a row that is done leaves once the hand does', () => {
  draw({ rows: before })
  sign('pointermove')
  act(() => void box.querySelector('li')?.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })))
  wait(5000)
  expect(left).toEqual([])
  sign('pointerleave')
  wait(300)
  expect(left).toEqual(['sh'])
})
