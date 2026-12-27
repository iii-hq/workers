import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import { ConversationRow } from './ConversationRow'
import {
  COMPACT_ROW_VIEW,
  type ConversationRowView,
  conversationThread,
} from './conversation-thread'
import { EVERY_STATUS, STORY_LONG_TITLE, storyChat } from './row-story-data'
import { SidebarDraftRow } from './thread-row/SidebarDraftRow'
import { sidebarRowContent } from './thread-row/sidebarRowContent'
import { cardLayout } from './thread-row/sidebarRowLines'
import './conversation-tree.css'

const meta = {
  title: 'Chat/ConversationRow',
  parameters: { layout: 'padded' },
} satisfies Meta

export default meta
type Story = StoryObj

const HARNESSES = [
  { ...BUILT_IN_HARNESS, id: 'claude-code', name: 'Claude Code' },
  { ...BUILT_IN_HARNESS, id: 'codex', name: 'Codex' },
  { ...BUILT_IN_HARNESS, id: 'cursor', name: 'Cursor' },
]
const CARD: ConversationRowView = {
  ...COMPACT_ROW_VIEW,
  variant: 'card',
  project: { name: 'acme-web', color: 'teal' },
  providers: new Map(HARNESSES.map((harness) => [harness.id, harness])),
}

/** The layout as the list would give it to this chat. */
function ownView(view: ConversationRowView, conversation: Conversation) {
  if (view.variant !== 'card') return view
  const content = sidebarRowContent({
    thread: conversationThread(conversation, {
      runningSubagentCount: view.runningSubagentCount,
    }),
    project: view.project,
    underProject: view.underProject,
    providerEntryByInstanceId: view.providers,
  })
  return { ...view, layout: cardLayout(view.layout, content) }
}

function Row({
  view,
  unsentText,
  conversation,
  finishedUnseen,
  depth,
}: {
  view?: ConversationRowView
  unsentText?: string
  conversation: Conversation
  finishedUnseen?: boolean
  depth?: number
}) {
  const run = { harness: 'claude-code', ...conversation }
  return (
    <ConversationRow
      view={view && ownView(view, run)}
      unsentText={unsentText}
      onDiscardDraft={unsentText ? fn() : undefined}
      conversation={run}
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

function List({
  width,
  narrow = false,
  view = COMPACT_ROW_VIEW,
}: {
  width: number
  narrow?: boolean
  view?: ConversationRowView
}) {
  const root = { ...view, touch: narrow }
  const child = { ...root, variant: 'folder' as const }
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
          <Row key={row.conversation.id} view={root} {...row} />
        ))}
        <Row
          view={{
            ...root,
            project: {
              name: 'infrastructure-and-release-tooling-monorepo',
              color: 'purple',
            },
          }}
          conversation={storyChat('long', STORY_LONG_TITLE, {
            status: 'working',
          })}
        />
        <Row
          view={child}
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

/** One line per chat: the title and the sign of its status. */
export const OneLine: Story = { render: () => <List width={280} /> }

/** The same on a phone, where the menu stays beside the sign. */
export const OneLineNarrow: Story = {
  render: () => <List width={375} narrow />,
}

/** The card: project, title, harness, and every status. */
export const Card: Story = { render: () => <List width={280} view={CARD} /> }

export const CardNarrow: Story = {
  render: () => <List width={375} narrow view={CARD} />,
}

/** Under a project's header the project is not repeated. */
export const UnderProject: Story = {
  render: () => (
    <div className="conversation-project-rows">
      <List width={280} view={{ ...CARD, underProject: true }} />
    </div>
  ),
}

/** What opens a line, or stands beside the title. */
export const Extras: Story = {
  render: () => (
    <div className="w-[280px] rounded-sm border border-edge bg-sidebar p-2">
      <div className="iii-ui-tree conversation-tree">
        <Row
          view={{ ...CARD, project: null }}
          conversation={storyChat('none', 'No project')}
        />
        <Row
          view={CARD}
          conversation={storyChat('handoff', 'Handed off twice', {
            earlierHarnesses: ['cursor', 'codex'],
          })}
        />
        <Row
          view={{ ...CARD, runningSubagentCount: 3 }}
          conversation={storyChat('busy', 'Three sub-agents at work', {
            status: 'working',
          })}
        />
        <Row
          view={CARD}
          unsentText="and then rename it"
          conversation={storyChat('draft', 'Something written, not sent')}
        />
        <Row
          view={{ ...CARD, variant: 'slim' }}
          conversation={storyChat('filed', 'Filed under Archived')}
        />
      </div>
    </div>
  ),
}

/** Chats that were written and never sent: a card, the open one, one line. */
export const Drafts: Story = {
  render: () => {
    const draft = {
      project: CARD.project,
      isActive: false,
      height: 64,
      onNavigate: fn(),
      onDiscard: fn(),
    }
    return (
      <div className="flex w-[280px] flex-col gap-1 rounded-sm border border-edge bg-sidebar p-2">
        <SidebarDraftRow {...draft} draftId="a" preview={STORY_LONG_TITLE} />
        <SidebarDraftRow {...draft} draftId="b" preview="2 files" isActive />
        <SidebarDraftRow
          {...draft}
          draftId="c"
          preview="Only in this tab"
          project={null}
          onlyInTab
        />
        <SidebarDraftRow
          {...draft}
          draftId="d"
          preview="One line"
          compact
          height={36}
        />
      </div>
    )
  },
}
