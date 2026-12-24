// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { loadChatDetail, saveChatDetail } from '@/lib/chat-detail'
import {
  GENERAL_ANCHOR,
  generalSearchFields,
} from '../lib/general-settings-index'
import { ChatDetailRow } from './ChatDetailRow'

afterEach(() => localStorage.clear())

it('shows the level, follows another tab and is found by search', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.createElement('div')
  document.body.append(host)
  const root = createRoot(host)
  await act(() => root.render(<ChatDetailRow />))
  const row = () => document.getElementById(GENERAL_ANCHOR.chatDetail)
  expect(row()?.textContent).toContain('Show all')

  await act(() => saveChatDetail('zen'))
  expect(row()?.textContent).toContain('Zen')
  expect(row()?.textContent).toContain(
    'Approvals, questions and failures always show.',
  )

  localStorage.setItem('iii-chat-detail', 'hide-all')
  await act(() =>
    window.dispatchEvent(
      new StorageEvent('storage', { key: 'iii-chat-detail' }),
    ),
  )
  expect(row()?.textContent).toContain('Hide all')
  await act(() => root.unmount())
  host.remove()

  expect(
    generalSearchFields(false).find(({ key }) => key === 'chat-detail')?.anchor,
  ).toBe(GENERAL_ANCHOR.chatDetail)
})

it('falls back to "Show all" for a value it does not know', () => {
  localStorage.setItem('iii-chat-detail', 'loud')
  expect(loadChatDetail()).toBe('all')
})
