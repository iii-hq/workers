import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setSessionListLeavesOutForTests } from '@/lib/sessions/api'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

const offered = vi.hoisted(() => new Map<string, boolean | undefined>())
vi.mock('./ConversationRow', async (original) => ({
  ...(await original<typeof import('./ConversationRow')>()),
  ConversationRow: (props: {
    conversation: Conversation
    hasSubagents?: boolean
  }) => {
    offered.set(props.conversation.id, props.hasSubagents)
    return null
  },
}))

afterEach(() => {
  offered.clear()
  setSessionListLeavesOutForTests(false)
})

const chat = (id: string, parentId?: string): Conversation => ({
  id,
  parentId,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
})

function render() {
  renderToStaticMarkup(
    <TooltipProvider>
      <ConversationSidebar
        conversations={[chat('parent'), chat('child', 'parent'), chat('alone')]}
        activeId={null}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
        onExport={vi.fn()}
      />
    </TooltipProvider>,
  )
}

describe('ConversationSidebar export of sub-agents', () => {
  it('offers them on a chat with sub-agents in the list', () => {
    render()
    expect(offered.get('parent')).toBe(true)
    expect(offered.get('alone')).toBe(false)
  })

  it('offers them on every chat while the list leaves some out', () => {
    setSessionListLeavesOutForTests(true)
    render()
    expect(offered.get('alone')).toBe(true)
  })
})
