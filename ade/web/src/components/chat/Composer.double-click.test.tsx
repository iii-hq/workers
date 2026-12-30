// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

/** Stop takes Send's place the moment a message is out. */

let root: Root
let now = 10_000
const onStop = vi.fn()
const onSubmit = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  // Another test's click is long ago.
  now += 60_000
  vi.spyOn(performance, 'now').mockImplementation(() => now)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const show = (isStreaming: boolean, { chat = 'a', box = 1 } = {}) =>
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
        initialText={isStreaming ? undefined : 'Sort the shed'}
        onSubmit={onSubmit}
        onStop={onStop}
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
    button.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true, detail }),
    )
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

it('not in the composer that takes over after the first message of a chat either', async () => {
  await show(false)
  await click('send message', 1)
  await show(true, { box: 2 })
  now += 200
  await click('stop generating', 2)
  expect(onStop).not.toHaveBeenCalled()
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
