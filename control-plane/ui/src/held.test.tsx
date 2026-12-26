// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type InputHTMLAttributes } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  Button: (p: ButtonHTMLAttributes<HTMLButtonElement>) => <button {...p} />,
  IconButton: (p: ButtonHTMLAttributes<HTMLButtonElement>) => <button {...p} />,
  Switch: (p: InputHTMLAttributes<HTMLInputElement>) => <input type="checkbox" {...p} />,
  DropdownMenuItem: (p: ButtonHTMLAttributes<HTMLButtonElement>) => <button {...p} />,
}))
import { Button, HELD, HeldNote, HeldProvider, Switch, useDown } from './held'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let box: HTMLElement
let say: (state: string) => void
const host = { iii: { addConnectionStateListener: (l: (s: string) => void) => ((say = l), () => {}) } } as unknown as Host

function Page() {
  const down = useDown(host)
  return (
    <HeldProvider held={down}>
      {down && <HeldNote />}
      <Button acts>Approve</Button>
      <Button>Details</Button>
      <Switch acts readOnly checked />
    </HeldProvider>
  )
}
const locked = () => [...box.querySelectorAll<HTMLButtonElement | HTMLInputElement>('button, input')].map((b) => b.disabled)
const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms))

beforeEach(() => {
  vi.useFakeTimers()
  box = document.createElement('div')
  root = createRoot(box)
  act(() => root.render(<Page />))
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
})

describe('without a connection', () => {
  it('locks what acts on the machine and says why; what only shows stays', () => {
    act(() => say('connected'))
    expect(locked()).toEqual([false, false, false])
    act(() => say('reconnecting'))
    wait(1000)
    expect(locked()).toEqual([true, false, true])
    expect(box.querySelector('button')?.title).toBe(HELD)
    expect(box.querySelector('[role=status]')?.textContent).toBe('No connection: buttons are locked')
    act(() => say('connected'))
    expect(locked()).toEqual([false, false, false])
    expect(box.querySelector('[role=status]')).toBeNull()
  })
  it('says nothing of a blink, nor before the first connection', () => {
    act(() => say('reconnecting'))
    wait(5000)
    expect(locked()).toEqual([false, false, false])
    act(() => say('connected'))
    act(() => say('reconnecting'))
    wait(500)
    act(() => say('connected'))
    wait(5000)
    expect(locked()).toEqual([false, false, false])
  })
})
