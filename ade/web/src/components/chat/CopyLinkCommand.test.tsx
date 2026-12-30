// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { shortcutClaimReason } from '@/lib/keybindings/registry'
import type { PageCommand } from '@/types/injectable-ui'
import { COPY_LINK_KEY, CopyLinkCommand } from './CopyLinkCommand'

let root: Root
let host: HTMLElement
let offered: readonly PageCommand[]
const commands = {
  register: (added: readonly PageCommand[]) => {
    offered = added
    return () => {
      offered = []
    }
  },
}
const writeText = vi.fn(async (_text: string) => {})
const render = (sessionId: string | null) =>
  act(async () =>
    root.render(<CopyLinkCommand commands={commands} sessionId={sessionId} />),
  )

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })
  vi.stubGlobal('isSecureContext', true)
  writeText.mockClear()
  offered = []
  host = document.createElement('div')
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

it('takes no key of the ADE, nor one it knows to be a browser’s', () => {
  for (const platform of ['mac', 'other'] as const)
    expect(shortcutClaimReason(COPY_LINK_KEY[platform][0], platform)).toBeNull()
})

it('copies the link to the chat, and says so for a moment', async () => {
  await render('s_1')
  await act(async () => offered[0].run())
  expect(writeText).toHaveBeenCalledExactlyOnceWith(
    `${window.location.origin}/#/chat/s_1`,
  )
  expect(host.textContent).toBe('Link copied')
  await act(async () => vi.advanceTimersByTime(2_000))
  expect(host.textContent).toBe('')
})

it('is not there for a chat without a link', async () => {
  await render(null)
  expect(offered).toEqual([])
})
