// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
let root: Root
let host: HTMLElement
const onSubmit = vi.fn()
const onResume = vi.fn()
const onStop = vi.fn()

beforeEach(() => {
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

it('a second click on Stop does not resume', async () => {
  let now = 1_000
  vi.spyOn(performance, 'now').mockImplementation(() => now)
  await show({ isStreaming: true })
  await click('stop generating')
  expect(onStop).toHaveBeenCalledOnce()
  await show({ isStreaming: false })
  now += 400
  await click('resume')
  expect(onResume).not.toHaveBeenCalled()
  now += 200
  await click('resume')
  expect(onResume).toHaveBeenCalledOnce()
})

it('a turn that ended by itself leaves the button ready at once', async () => {
  await show({ isStreaming: true })
  await show({ isStreaming: false })
  await click('resume')
  expect(onResume).toHaveBeenCalledOnce()
})
