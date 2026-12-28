// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { BUILT_IN_HARNESS, type HarnessEntry } from '@/lib/harnesses'
import { ComposerHarnessNotice, PickerHarnessNotices } from './HarnessNotice'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const TEXT =
  'Grok Build (Cursor) runs on your Cursor account. Cursor bills it to your plan, separately from an xAI or Grok subscription. Your messages and the code it reads go to Cursor.'
const grok: HarnessEntry = {
  ...BUILT_IN_HARNESS,
  id: 'acp-grok-build-cursor',
  name: 'Grok Build (Cursor)',
  notice: { text: TEXT, url: new URL('https://cursor.com/pricing?plan=pro') },
  full_only: true,
}
const FULL_ONLY = 'Grok Build (Cursor) runs on Full only.'
const MEANS =
  'In full mode every function runs in this conversation with no prompt, including file writes, shell commands and messages.'

let root: Root
let host: HTMLDivElement
const onFull = vi.fn()
beforeEach(() => {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  onFull.mockClear()
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
})

const show = (
  harness: HarnessEntry,
  over: {
    fresh?: boolean
    mode?: PermissionMode | null
    disabled?: boolean
  } = {},
) =>
  act(async () =>
    root.render(
      <ComposerHarnessNotice
        harness={harness}
        fresh
        mode="manual"
        disabled={false}
        onFull={onFull}
        {...over}
      />,
    ),
  )
const box = () => host.querySelector('[data-harness-notice]')
const button = () => host.querySelector('button')

it('says nothing for a harness that says nothing', async () => {
  await show(BUILT_IN_HARNESS)
  expect(host.textContent).toBe('')
  expect(box()).toBeNull()
})

it('shows the whole notice, with a link that names where it leads', async () => {
  await show(grok, { mode: 'full' })
  expect(box()?.textContent).toBe(`${TEXT} More at cursor.com`)
  const link = host.querySelector('a')
  expect(link?.href).toBe('https://cursor.com/pricing?plan=pro')
  expect(link?.rel).toBe('noreferrer')
  expect(button()).toBeNull()
})

it('keeps the notice to a chat without a message', async () => {
  await show(grok, { mode: 'full', fresh: false })
  expect(box()).toBeNull()
})

it.each(['manual', 'auto'] as const)(
  'asks for Full in a chat on %s, also after its first message',
  async (mode) => {
    await show(grok, { mode, fresh: false })
    expect(box()?.textContent).toBe(`${FULL_ONLY} ${MEANS}Enable full`)
    const describedBy = button()?.getAttribute('aria-describedby') ?? ''
    expect(document.getElementById(describedBy)?.textContent).toBe(
      `${FULL_ONLY} ${MEANS}`,
    )
    // Shown is not pressed.
    expect(onFull).not.toHaveBeenCalled()
    await act(async () => button()?.click())
    expect(onFull).toHaveBeenCalledTimes(1)
  },
)

it('tells a press by key from one by pointer', async () => {
  await show(grok)
  const press = (detail: number) =>
    act(async () => {
      button()?.dispatchEvent(
        new MouseEvent('click', { bubbles: true, detail }),
      )
    })
  await press(0)
  await press(1)
  expect(onFull.mock.calls).toEqual([[true], [false]])
})

it('leaves the mode alone while a turn runs', async () => {
  await show(grok, { disabled: true })
  expect(button()?.disabled).toBe(true)
})

it('has nothing to ask where the chat has no mode or it is not read yet', async () => {
  await show(grok, { mode: null, fresh: false })
  expect(box()).toBeNull()
})

it('is read out as it comes', async () => {
  await show(BUILT_IN_HARNESS)
  const status = host.querySelector('[role=status]')
  await show(grok)
  expect(host.querySelector('[role=status]')).toBe(status)
  expect(status?.textContent).toBe(`${TEXT} ${FULL_ONLY}`)
})

it('has a line for each sentence in the picker, and none for the other harnesses', async () => {
  const bare = { ...grok, id: 'acp-b', name: 'B', notice: undefined }
  await act(async () =>
    root.render(<PickerHarnessNotices harnesses={[BUILT_IN_HARNESS]} />),
  )
  expect(host.textContent).toBe('')
  await act(async () =>
    root.render(
      <PickerHarnessNotices harnesses={[BUILT_IN_HARNESS, grok, bare]} />,
    ),
  )
  expect([...host.querySelectorAll('p')].map((p) => p.textContent)).toEqual([
    FULL_ONLY,
    `${TEXT} More at cursor.com`,
    'B runs on Full only.',
  ])
})
