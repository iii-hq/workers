// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { Device, DeviceApi, TouchPoint } from '../lib/api'
import { useControl } from './control'
import { createInputQueue, type InputQueue } from './live'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const DEVICE: Device = {
  worker: 'ios-simulator',
  udid: 'U1',
  name: 'iPhone',
  state: 'Booted',
  runtime: '',
  device_type: '',
  available: true,
  streaming: true,
  recording: false,
}

const MINE = { yours: true, since_ms: 0, until_ms: 0 }

/** What reached the worker, in order. */
let log: string[]
let problems: string[]
/** What the worker says to somebody who asks for control. */
let answer: () => Promise<unknown>
let page: ReturnType<typeof useControl>
let root: Root

const api = {
  control: async (_udid: string, seconds: number) => {
    log.push(`control ${seconds}`)
    return seconds > 0 ? answer() : undefined
  },
  touch: async (_udid: string, point: TouchPoint) => {
    log.push(point.phase)
  },
} as unknown as DeviceApi

const onProblem = (message: string) => {
  problems.push(message)
}

function Page({ input }: { input: InputQueue }) {
  page = useControl(api, DEVICE, input, true, onProblem)
  return null
}

/** Let everything that waits for the worker go on. */
const settle = () => act(async () => new Promise<void>((done) => setTimeout(done, 0)))

const tap = () => {
  page.driven?.touch({ phase: 'down', x: 1, y: 1 })
  page.driven?.touch({ phase: 'move', x: 2, y: 2 })
  page.driven?.touch({ phase: 'up', x: 2, y: 2 })
}

describe('what a person does on the screen', () => {
  beforeEach(() => {
    log = []
    problems = []
    answer = async () => MINE
    root = createRoot(document.createElement('div'))
    const input = createInputQueue(api, DEVICE.udid, onProblem)
    act(() => root.render(<Page input={input} />))
  })
  afterEach(() => act(() => root.unmount()))

  it('takes control first, and once', async () => {
    tap()
    tap()
    await settle()
    expect(log).toEqual(['control 60', 'down', 'move', 'up', 'down', 'move', 'up'])
  })

  it('goes nowhere when control can not be had', async () => {
    answer = () => Promise.reject(new Error('no answer'))
    tap()
    await settle()
    expect(log).toEqual(['control 60'])
    expect(problems).toEqual(['no answer'])

    answer = async () => ({ ...MINE, yours: false })
    tap()
    await settle()
    expect(log).toEqual(['control 60', 'control 60'])
    expect(problems[1]).toContain('Somebody else has control')

    // The next touch asks again.
    answer = async () => MINE
    tap()
    await settle()
    expect(log.slice(2)).toEqual(['control 60', 'down', 'move', 'up'])
  })

  it('asks for control again right after giving it back', async () => {
    tap()
    await settle()
    await act(() => page.giveBack())
    log = []
    tap()
    await settle()
    expect(log).toEqual(['control 60', 'down', 'move', 'up'])
  })

  it('takes nothing back with what was still waiting', async () => {
    let arrive = () => {}
    page.driven?.run(
      () =>
        new Promise<void>((done) => {
          arrive = done
        }),
    )
    tap()
    await settle()
    await act(() => page.giveBack())
    arrive()
    await settle()
    expect(log).toEqual(['control 60', 'control 0'])
  })
})
