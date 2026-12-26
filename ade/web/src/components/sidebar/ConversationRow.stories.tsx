import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import type { Conversation } from '@/types/chat'
import { ConversationRow } from './ConversationRow'
import { EVERY_STATUS, STORY_LONG_TITLE, storyChat } from './row-story-data'
import './conversation-tree.css'

const meta = {
  title: 'Chat/ConversationRow',
  parameters: { layout: 'padded' },
} satisfies Meta

export default meta
type Story = StoryObj

function Row({
  conversation,
  finishedUnseen,
  depth,
}: {
  conversation: Conversation
  finishedUnseen?: boolean
  depth?: number
}) {
  return (
    <ConversationRow
      conversation={conversation}
      active={false}
      finishedUnseen={finishedUnseen}
      depth={depth}
      onSelect={fn()}
      onRename={fn()}
      onRemove={fn()}
      onTogglePin={fn()}
    />
  )
}

function List({ width, narrow }: { width: number; narrow?: boolean }) {
  return (
    <div
      className="rounded-sm border border-edge bg-sidebar p-2"
      style={{ width }}
    >
      <div
        className="iii-ui-tree conversation-tree"
        data-narrow={narrow || undefined}
      >
        {EVERY_STATUS.map((row) => (
          <Row key={row.conversation.id} {...row} />
        ))}
        <Row
          conversation={storyChat('long', STORY_LONG_TITLE, {
            status: 'working',
          })}
        />
        <Row
          depth={1}
          conversation={storyChat('child', 'A sub-agent, held for a yes', {
            parentId: 'long',
            status: 'working',
            needsYou: 'approval',
          })}
        />
      </div>
    </div>
  )
}

/** One line per chat: the state glyph, the title, the status in words. */
export const OneLine: Story = { render: () => <List width={280} /> }

/** The same on a phone, where the menu stays beside the words. */
export const OneLineNarrow: Story = {
  render: () => <List width={375} narrow />,
}
