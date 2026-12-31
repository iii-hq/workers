// @vitest-environment jsdom
import { act, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { NO_READING } from '@/hooks/use-chat-reading'
import type { Conversation } from '@/types/chat'
import { useFinishedUnseen } from './finished-unseen'

type Row = Pick<Conversation, 'id' | 'status' | 'updatedAt'>

const nothingOpen: ReadonlySet<string> = new Set()
let unseen: ReadonlySet<string>

/** Like the chat panel, it has other state that moves with the list. */
function Panel({ rows }: { rows: Row[] }) {
  const [, setCount] = useState(0)
  useEffect(() => {
    if (rows.length > 0) setCount((count) => count + 1)
  }, [rows])
  unseen = useFinishedUnseen(rows, nothingOpen, NO_READING, 0)
  return null
}

afterEach(() => {
  localStorage.clear()
  vi.unstubAllGlobals()
})

it('marks a chat that finished while the panel had another update waiting', () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const root = createRoot(document.createElement('div'))
  const show = (status: Row['status']) =>
    act(() => root.render(<Panel rows={[{ id: 'a', status, updatedAt: 1 }]} />))
  show('working')
  show('done')
  expect([...unseen]).toEqual(['a'])
  act(() => root.unmount())
})
