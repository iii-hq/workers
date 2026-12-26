import type { Meta, StoryObj } from '@storybook/react-vite'
import { useState } from 'react'
import { fn } from 'storybook/test'
import { PageSidebar } from '@/components/ui/PageChrome'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { setHarnessCatalogForTests } from '@/lib/harnesses'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'
import { conversationBadges } from './conversation-badges'

const NOW = Date.now()
const MIN = 60_000
const HOUR = 60 * MIN
const DAY = 24 * HOUR

function conversation(
  partial: Partial<Conversation> & { id: string; title: string },
): Conversation {
  return {
    model: null,
    messages: [],
    createdAt: NOW - DAY,
    updatedAt: NOW - DAY,
    ...partial,
  }
}

/** Made-up links, as `harness::link` keeps them. */
const link = (
  kind: 'pull_request' | 'issue',
  number: number,
  category: string,
  extra: Record<string, unknown> = {},
) => ({
  id: `${kind}:github.com/acme/shop#${number}`,
  kind,
  provider: 'github',
  host: 'github.com',
  scope: 'acme/shop',
  key: String(number),
  label: `#${number}`,
  url: `https://github.com/acme/shop/${kind === 'issue' ? 'issues' : 'pull'}/${number}`,
  title: `Change ${number}`,
  state: { category },
  ...extra,
})

/* Mirrors the shapes the tree renders: profile-tinted roots, a root with
   agent- and observer-spawned children, live/error/waiting status, a plain chat, and
   a title long enough to truncate against the caret. */
const CONVERSATIONS: Conversation[] = [
  conversation({
    id: 'launch',
    workingDir: '/home/me/harness',
    sessionMetadata: {
      linked_items: [
        link('pull_request', 482, 'open'),
        link('issue', 7, 'open'),
      ],
    },
    title: 'Harness launch',
    updatedAt: NOW - 2 * MIN,
    status: 'working',
    agentProfile: {
      id: 'p-launch',
      name: 'Launch',
      icon: 'code',
      color: 'green',
    },
  }),
  conversation({
    id: 'post-launch',
    workingDir: '/home/me/harness',
    title: 'Harness post launch',
    updatedAt: NOW - 25 * MIN,
    // Its turn finished while observing: waiting, not idle.
    status: 'done',
    waitingOn: { observers: 1, labels: ['PR #2627 checks finish'] },
    agentProfile: {
      id: 'p-post',
      name: 'Post launch',
      icon: 'review',
      color: 'amber',
    },
  }),
  conversation({
    id: 'eval',
    workingDir: '/home/me/harness',
    title: 'Harness eval',
    updatedAt: NOW - 3 * HOUR,
    status: 'error',
    statusReason: 'model unavailable',
    agentProfile: { id: 'p-eval', name: 'Eval', icon: 'test', color: 'rose' },
  }),
  conversation({
    id: 'console',
    workingDir: '/home/me/workers/ade',
    title: 'Console UX revamp',
    updatedAt: NOW - 5 * HOUR,
    // The agent asked a question (`harness::ask`) and waits on the answer.
    status: 'done',
    statusReason: 'awaiting answer',
    agentProfile: {
      id: 'p-design',
      name: 'Design',
      icon: 'design',
      color: 'blue',
    },
  }),
  conversation({
    id: 'documents',
    workingDir: '/home/me/docs',
    title: 'Documents',
    updatedAt: NOW - 8 * HOUR,
    agentProfile: { id: 'p-docs', name: 'Docs', icon: 'docs', color: 'purple' },
  }),
  conversation({
    id: 'documents-search',
    title: 'Testing harness release notes against the changelog',
    parentId: 'documents',
    createdAt: NOW - 7 * HOUR,
    updatedAt: NOW - 7 * HOUR,
    spawnedBy: 'agent',
    subagentAppearance: { name: 'Researcher', icon: 'search', color: 'teal' },
  }),
  conversation({
    id: 'documents-sync',
    title: 'Daily sync',
    parentId: 'documents',
    createdAt: NOW - 6 * HOUR,
    updatedAt: NOW - 6 * HOUR,
    spawnedBy: 'observer',
  }),
  conversation({
    id: 'documents-roadmap',
    title: 'Roadmap plan',
    parentId: 'documents',
    createdAt: NOW - 5 * HOUR,
    updatedAt: NOW - 5 * HOUR,
    status: 'done',
    waitingOn: { observers: 2, labels: ['roadmap.md changed', 'every Monday'] },
    spawnedBy: 'agent',
    subagentAppearance: { name: 'Planner', icon: 'docs', color: 'amber' },
  }),
  conversation({
    id: 'functions',
    title: 'Migrate the queue worker',
    description: 'Moving the retry policy into config',
    updatedAt: NOW - 1 * MIN,
    status: 'working',
    statusReason: 'running tools',
  }),
  conversation({
    id: 'compacting',
    title: 'Long research thread',
    updatedAt: NOW - 3 * MIN,
    status: 'working',
    statusReason: 'compacting context',
  }),
  conversation({
    id: 'registry',
    title: 'Workers registry',
    description: 'Draft PR #1942 open for review',
    updatedAt: NOW - 40 * MIN,
    // Finished while the reader was in another chat.
    status: 'done',
  }),
  conversation({
    id: 'stopped',
    title: 'Rename the CLI flags',
    updatedAt: NOW - 2 * DAY,
    status: 'done',
    statusReason: 'stopped',
  }),
  /* Machine-made sessions: hidden by the default Type filter (User), shown
     with a mono tag once the filter admits their kind. */
  conversation({
    id: 'e2e-sandbox',
    workingDir: '/home/me/harness-e2e',
    title: 'Shell coder sandbox',
    kind: 'e2e',
    updatedAt: NOW - 3 * HOUR,
  }),
  conversation({
    id: 'e2e-sandbox-probe',
    title: 'Probe runner',
    parentId: 'e2e-sandbox',
    createdAt: NOW - 3 * HOUR,
    updatedAt: NOW - 3 * HOUR,
    spawnedBy: 'agent',
  }),
  conversation({
    id: 'nightly',
    title: 'Nightly changelog digest',
    kind: 'automation',
    updatedAt: NOW - 9 * HOUR,
  }),
  conversation({
    id: 'debts',
    title: 'Tech debts',
    sessionMetadata: {
      linked_items: [1, 2, 3].map((position) =>
        link('pull_request', 480 + position, position < 2 ? 'merged' : 'open', {
          stack: { id: 's1', size: 3, position },
        }),
      ),
    },
    updatedAt: NOW - 4 * DAY,
  }),
]

const FINISHED_UNSEEN: ReadonlySet<string> = new Set(['registry'])

function Sidebar({ narrow, width }: { narrow?: boolean; width: number }) {
  const [activeId, setActiveId] = useState<string | null>('console')
  return (
    <div className="flex h-[700px] overflow-hidden rounded-sm border border-edge">
      <PageSidebar style={{ width }} narrow={narrow}>
        <ConversationSidebar
          conversations={CONVERSATIONS}
          activeId={activeId}
          narrow={narrow}
          onSelect={setActiveId}
          onRename={fn()}
          onRemove={fn()}
          finishedUnseen={FINISHED_UNSEEN}
          badgesOf={conversationBadges}
        />
      </PageSidebar>
    </div>
  )
}

const meta = {
  title: 'Chat/ConversationSidebar',
  parameters: { layout: 'padded' },
} satisfies Meta

export default meta
type Story = StoryObj

/** The wide pane: 28px rows, tinted glyphs, caret after the label, hover X. */
export const Wide: Story = {
  render: () => <Sidebar width={272} />,
}

/** The list as the whole phone-sized page: touch rows and visible actions. */
export const Narrow: Story = {
  render: () => <Sidebar width={375} narrow />,
}

const HARNESS_CAPS = {
  model: true,
  effort: true,
  profiles: false,
  attachments: true,
  compact: true,
  stop: true,
  switch_from: false,
  switch_to: false,
  background: false,
}
const harness = (id: string, name: string) => ({
  id,
  name,
  description: '',
  worker: id,
  state: 'ready' as const,
  capabilities: HARNESS_CAPS,
})

/** Chats on several harnesses, grouped by the harness that runs them (the
 *  view menu's Group by Harness): the logo once per section, the rows keep
 *  only their state dots. */
export const WithHarnesses: Story = {
  beforeEach: () => {
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({ kinds: ['user'], grouping: 'harness', sort: 'updated' }),
    )
    setChatCapabilitiesForTests({ harnesses: true })
    setHarnessCatalogForTests({
      default: 'iii',
      harnesses: [
        harness('iii', 'iii'),
        harness('acp-claude', 'Claude Code'),
        harness('codex', 'Codex'),
        harness('acp-cursor', 'Cursor'),
        harness('acp-gemini', 'Gemini CLI'),
      ],
    })
    return () => {
      setChatCapabilitiesForTests(null)
      setHarnessCatalogForTests(null)
      localStorage.removeItem('iii-chat-list-view')
      localStorage.removeItem('iii-chat-grouping-chosen')
    }
  },
  render: () => {
    const list: Conversation[] = [
      conversation({
        id: 'h1',
        title: 'Port the parser to Rust',
        harness: 'acp-claude',
        status: 'working',
        updatedAt: NOW - MIN,
      }),
      conversation({
        id: 'h2',
        title: 'Fix flaky upload test',
        harness: 'codex',
        status: 'done',
        statusReason: 'awaiting answer',
        updatedAt: NOW - 4 * MIN,
      }),
      conversation({
        id: 'h3',
        title: 'Billing webhook retries',
        updatedAt: NOW - 9 * MIN,
        status: 'working',
      }),
      conversation({
        id: 'h4',
        title: 'Landing page copy pass',
        harness: 'acp-claude',
        updatedAt: NOW - 30 * MIN,
      }),
      conversation({
        id: 'h5',
        title: 'Refactor the auth hooks',
        harness: 'acp-cursor',
        updatedAt: NOW - 2 * HOUR,
      }),
      conversation({
        id: 'h6',
        title: 'Workers registry',
        updatedAt: NOW - 3 * HOUR,
      }),
      conversation({
        id: 'h7',
        title: 'Go service benchmarks',
        harness: 'acp-gemini',
        updatedAt: NOW - 5 * HOUR,
        status: 'error',
        statusReason: 'model unavailable',
      }),
      conversation({
        id: 'h8',
        title: 'Release notes draft',
        harness: 'codex',
        updatedAt: NOW - 6 * HOUR,
      }),
      conversation({
        id: 'h9',
        title: 'Tech debts',
        updatedAt: NOW - 8 * HOUR,
      }),
    ]
    return (
      <div className="flex h-[520px] overflow-hidden rounded-sm border border-edge">
        <PageSidebar style={{ width: 280 }}>
          <ConversationSidebar
            conversations={list}
            activeId="h5"
            onSelect={fn()}
            onRename={fn()}
            onRemove={fn()}
          />
        </PageSidebar>
      </div>
    )
  },
}
