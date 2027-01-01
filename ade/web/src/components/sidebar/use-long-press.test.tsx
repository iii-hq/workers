// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useLongPress } from './use-long-press'

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

let host: HTMLDivElement
let root: Root
const onHold = vi.fn()
const onClick = vi.fn()
const onDragStart = vi.fn()

function Row({ enabled = true }: { enabled?: boolean }) {
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a bare stand-in for a row.
    // biome-ignore lint/a11y/useKeyWithClickEvents: as above.
    <div
      data-row=""
      {...useLongPress(onHold, enabled)}
      onClick={onClick}
      onDragStart={onDragStart}
    >
      <button type="button">More</button>
    </div>
  )
}

const row = () => host.querySelector<HTMLElement>('[data-row]') as HTMLElement

function fire(
  type: string,
  {
    target = row(),
    x = 0,
    pointerType = 'touch',
  }: { target?: Element; x?: number; pointerType?: string } = {},
) {
  const event = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    clientX: x,
  })
  Object.assign(event, { pointerType, isPrimary: true })
  act(() => void target.dispatchEvent(event))
  return event
}

const hold = () => act(() => void vi.advanceTimersByTime(500))

beforeEach(() => {
  vi.useFakeTimers()
  vi.clearAllMocks()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<Row />))
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.useRealTimers()
})

describe('useLongPress', () => {
  it('opens on a held finger, and the release opens nothing else', () => {
    fire('pointerdown')
    hold()
    expect(onHold).toHaveBeenCalledOnce()
    fire('pointerup')
    fire('click')
    expect(onClick).not.toHaveBeenCalled()
    // The next tap is a tap again.
    fire('pointerdown')
    fire('pointerup')
    fire('click')
    expect(onClick).toHaveBeenCalledOnce()
  })

  it('takes a finger that moves as a scroll', () => {
    fire('pointerdown')
    fire('pointermove', { x: 30 })
    hold()
    expect(onHold).not.toHaveBeenCalled()
  })

  it('leaves a mouse, and the row’s own buttons, alone', () => {
    fire('pointerdown', { pointerType: 'mouse' })
    hold()
    fire('pointerdown', { target: host.querySelector('button') as Element })
    hold()
    expect(onHold).not.toHaveBeenCalled()
  })

  it('keeps the phone from dragging a held row; a mouse still drags it', () => {
    fire('pointerdown')
    expect(fire('dragstart').defaultPrevented).toBe(true)
    expect(onDragStart).not.toHaveBeenCalled()
    fire('pointerup')
    fire('pointerdown', { pointerType: 'mouse' })
    expect(fire('dragstart').defaultPrevented).toBe(false)
    expect(onDragStart).toHaveBeenCalledOnce()
  })

  it('does nothing while off', () => {
    act(() => root.render(<Row enabled={false} />))
    fire('pointerdown')
    hold()
    expect(onHold).not.toHaveBeenCalled()
  })
})
