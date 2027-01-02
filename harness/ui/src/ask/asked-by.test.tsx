import type { Host } from '@iii-dev/console-ui'
import type { ReactElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import type { AskEntry } from '../lib/ask'
import { AskedBy } from './asked-by'

const openConversation = vi.fn()
const line = (permission: AskEntry['permission'], chat: object = { openConversation }, settled = false) =>
  AskedBy({
    host: { chat } as unknown as Host,
    entry: { session_id: 's1', question_id: 'q1', state: 'open', permission },
    settled,
  })
const text = (element: ReactElement | null) => renderToStaticMarkup(element).replace(/<[^>]+>/g, '')

const subagent = { session_id: 'child', name: 'Look into the tests' }

// Prevents: a sub-agent's request that reads as the chat's own agent's.
it('names the sub-agent that asks and opens its chat', () => {
  const asks = line({ subagent }) as ReactElement<{ children: ReactElement<{ onClick: () => void }>[] }>
  expect(text(asks)).toBe('Look into the tests asks')
  asks.props.children[0].props.onClick()
  expect(openConversation).toHaveBeenCalledWith('child')
  expect(text(line({ subagent }, undefined, true))).toBe('Look into the tests asked')
})

// Prevents: a link that does nothing in a console that can't open a chat.
it('only names it where its chat cannot be opened', () => {
  const html = renderToStaticMarkup(line({ subagent }, {}))
  expect(html).toContain('Look into the tests')
  expect(html).not.toContain('<button')
})

// Prevents: a stray line on the cards of the chat's own agent.
it('says nothing when no sub-agent asks', () => {
  expect(line({ subagent: null })).toBeNull()
  expect(line(undefined)).toBeNull()
})
