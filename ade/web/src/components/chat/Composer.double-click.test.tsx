// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import {
  afterEach,
  beforeEach,
  expect,
  it,
  type MockInstance,
  vi,
} from 'vitest'
import { Composer } from './Composer'

/** Stop takes Send's place the moment a message is out. */

let root: Root
let now = 10_000
let clock: MockInstance<() => number>
const onStop = vi.fn()
const onSubmit = vi.fn()
const onResume = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  // Another test's click is long ago.
  now += 60_000
  clock = vi.spyOn(performance, 'now').mockImplementation(() => now)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const show = (
  isStreaming: boolean,
  { chat = 'a', box = 1, stopped = false } = {},
) =>
  act(async () =>
    root.render(
      <Composer
        key={`${chat} ${box}`}
        sessionId={chat}
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        initialText={isStreaming || stopped ? undefined : 'Sort the shed'}
        onSubmit={onSubmit}
        onStop={onStop}
        onResume={stopped ? onResume : undefined}
        isStreaming={isStreaming}
        queueWhileStreaming
      />,
    ),
  )
/** `detail` counts the clicks of a pointer; one that a key makes has none. */
const click = (label: string, detail: number) =>
  act(async () => {
    const button = document.querySelector(`[aria-label="${label}"]`)
    if (!button) throw new Error(`no button "${label}"`)
    const event = new MouseEvent('click', {
      bubbles: true,
      cancelable: true,
      detail,
    })
    Object.defineProperty(event, 'timeStamp', { value: now })
    button.dispatchEvent(event)
  })

it('the second click of a double click on Send does not stop the agent', async () => {
  await show(false)
  await click('send message', 1)
  expect(onSubmit).toHaveBeenCalledOnce()
  await show(true)
  now += 200
  await click('stop generating', 2)
  expect(onStop).not.toHaveBeenCalled()
  now += 400
  await click('stop generating', 1)
  expect(onStop).toHaveBeenCalledOnce()
})

it('nor does the second click of one on Resume', async () => {
  await show(false, { stopped: true })
  // Not one that was still meant for Stop.
  now += 1_000
  await click('resume', 1)
  expect(onResume).toHaveBeenCalledOnce()
  await show(true)
  now += 200
  await click('stop generating', 2)
  expect(onStop).not.toHaveBeenCalled()
  now += 400
  await click('stop generating', 1)
  expect(onStop).toHaveBeenCalledOnce()
})

it('not in the composer that takes over after the first message of a chat either', async () => {
  await show(false)
  await click('send message', 1)
  await show(true, { box: 2 })
  now += 200
  await click('stop generating', 2)
  expect(onStop).not.toHaveBeenCalled()
})

it('nor when the page was busy and gets round to that click late', async () => {
  await show(false)
  await click('send message', 1)
  await show(true)
  now += 200
  clock.mockReturnValue(now + 5_000)
  await click('stop generating', 2)
  expect(onStop).not.toHaveBeenCalled()
})

it('nor a second click before the page got round to the first', async () => {
  // Both on Send, 700 ms apart; the page comes to them after two seconds.
  await show(false)
  const first = now
  clock.mockReturnValue(first + 2_000)
  await click('send message', 1)
  await show(true)
  now = first + 700
  clock.mockReturnValue(first + 2_050)
  await click('stop generating', 1)
  expect(onStop).not.toHaveBeenCalled()
  now = first + 2_600
  await click('stop generating', 1)
  expect(onStop).toHaveBeenCalledOnce()
})

it('a key stops at once', async () => {
  await show(false)
  await click('send message', 1)
  await show(true)
  now += 200
  await click('stop generating', 0)
  expect(onStop).toHaveBeenCalledOnce()
})

it('and so does a click in another chat', async () => {
  await show(false)
  await click('send message', 1)
  await show(true, { chat: 'b' })
  now += 200
  await click('stop generating', 1)
  expect(onStop).toHaveBeenCalledOnce()
})
