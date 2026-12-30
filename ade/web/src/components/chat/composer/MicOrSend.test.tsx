// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { MicOrSend } from './MicOrSend'

let root: Root
beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const show = (stops: boolean, asks = false) =>
  act(async () =>
    root.render(
      <MicOrSend
        sends={false}
        stops={stops}
        asks={asks}
        actions={<button type="button">Speak</button>}
      >
        <button type="button">Send</button>
      </MicOrSend>,
    ),
  )
/** Both stand there, so the microphone isn't where Stop was. */
const keepsPlace = () =>
  document.querySelector('.composer-end')?.hasAttribute('data-stops')
const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

// Prevents: a click meant for Stop that starts a recording.
it("keeps the microphone out of Stop's place for a moment", async () => {
  await show(true)
  await show(false)
  expect(keepsPlace()).toBe(true)
  await pass(499)
  expect(keepsPlace()).toBe(true)
  await pass(1)
  expect(keepsPlace()).toBe(false)
})

it('and until it is known whether Resume comes there', async () => {
  await show(true)
  await show(false, true)
  await pass(3_000)
  expect(keepsPlace()).toBe(true)
  await show(false)
  await pass(500)
  expect(keepsPlace()).toBe(false)
})

it('a chat that is only opened has the microphone at once', async () => {
  await show(false, true)
  expect(keepsPlace()).toBe(false)
})
