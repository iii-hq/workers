// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Composer } from './Composer'
import { stopPutsTextBack } from './use-stop-landed'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
let root: Root
let host: HTMLElement
const onSubmit = vi.fn()
const onResume = vi.fn()
const onStop = vi.fn()

// A button that has just changed is not clicked yet: the clock stands well
// after the last test's Stop, and each test moves it.
let now = 0
const later = (ms: number) => {
  now += ms
}

beforeEach(() => {
  now += 60_000
  vi.spyOn(performance, 'now').mockImplementation(() => now)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  for (const fn of [onSubmit, onResume, onStop]) fn.mockReset()
})
afterEach(async () => {
  vi.restoreAllMocks()
  await act(async () => root.unmount())
  document.body.replaceChildren()
})

const show = (more: Partial<Parameters<typeof Composer>[0]> = {}) =>
  act(async () =>
    root.render(
      <Composer
        model="test-model"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        onStop={onStop}
        onResume={onResume}
        queueWhileStreaming
        externalInput={false}
        {...more}
      />,
    ),
  )
const button = (label: string) =>
  host.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)
const click = (label: string) => act(async () => button(label)?.click())

it('an empty box resumes', async () => {
  await show()
  later(500)
  expect(button('send message')).toBeNull()
  await click('resume')
  expect(onResume).toHaveBeenCalledOnce()
  expect(onSubmit).not.toHaveBeenCalled()
})

it('something written is sent', async () => {
  await show({ initialText: 'Do this instead' })
  expect(button('resume')).toBeNull()
  await click('send message')
  expect(onSubmit).toHaveBeenCalledOnce()
  expect(onResume).not.toHaveBeenCalled()
})

it('only spaces count as nothing written', async () => {
  await show({ initialText: '   ' })
  later(500)
  await click('resume')
  expect(onResume).toHaveBeenCalledOnce()
  expect(onSubmit).not.toHaveBeenCalled()
})

it('without anything to go on with it is the send button', async () => {
  await show({ onResume: undefined })
  expect(button('resume')).toBeNull()
  expect(button('send message')).not.toBeNull()
})

it('is locked while the click is not answered', async () => {
  await show({ resuming: true })
  expect(button('resume')?.disabled).toBe(true)
  expect(button('resume')?.getAttribute('aria-busy')).toBe('true')
})

it('a second click on Stop does not resume, however late Resume comes', async () => {
  await show({ isStreaming: true, onResume: undefined })
  await click('stop generating')
  expect(onStop).toHaveBeenCalledOnce()
  // ChatView stops counting the turn at the click, the harness offers Resume
  // once it has ended.
  await show({ onResume: undefined })
  later(2_000)
  await show()
  later(400)
  await click('resume')
  expect(onResume).not.toHaveBeenCalled()
  later(100)
  await click('resume')
  expect(onResume).toHaveBeenCalledOnce()
})

it('a click on Stop that came after the end does not resume', async () => {
  await show({ isStreaming: true })
  await show()
  await click('resume')
  expect(onResume).not.toHaveBeenCalled()
})

it('text that a Stop put back is not sent by a second click', async () => {
  await show({ isStreaming: true, onResume: undefined })
  await click('stop generating')
  await act(async () => root.render(null))
  later(2_000)
  stopPutsTextBack()
  await show({ initialText: 'Queued', onResume: undefined })
  later(400)
  await click('send message')
  expect(onSubmit).not.toHaveBeenCalled()
  later(100)
  await click('send message')
  expect(onSubmit).toHaveBeenCalledOnce()
})
