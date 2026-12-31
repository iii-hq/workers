import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn, userEvent, within } from 'storybook/test'
import { ConversationSidebar } from '@/components/sidebar/ConversationSidebar'
import { PageSidebar } from '@/components/ui/PageChrome'
import { seedClaudeAccountsForTests } from '@/lib/backend/claude-accounts'
import { seedProviderQuotasForTests } from '@/lib/backend/provider-quota'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  seedTerminalSessionsForTests,
  type TerminalSession,
  type TerminalSessions,
} from '@/lib/terminal-sessions'
import { usageFixture } from '@/stories/fixtures/claude-accounts-fixtures'
import type { Conversation } from '@/types/chat'
import {
  TerminalSessionsButton,
  TerminalSessionsNotice,
} from './TerminalSessionsNotice'

const NOW = Date.now()
const MIN = 60_000

const LOGIN: TerminalSession = {
  id: '11111111-0000-4000-8000-000000000000',
  title: 'Fix the login redirect',
  cwd: '/home/me/acme-web',
  startedAtMs: NOW - 2 * MIN,
}
const EXPORT: TerminalSession = {
  id: '22222222-0000-4000-8000-000000000000',
  title: 'Add retries to the export job',
  cwd: '/home/me/billing',
  startedAtMs: NOW - 6 * MIN,
}
const BUILD: TerminalSession = {
  id: '33333333-0000-4000-8000-000000000000',
  title: 'Why is the build slow?',
  cwd: '/home/me/acme-web',
  startedAtMs: NOW - 11 * MIN,
}

const CHATS: Conversation[] = [
  ['Port the parser to Rust', 1],
  ['Billing webhook retries', 9],
  ['Landing page copy pass', 30],
  ['Workers registry', 180],
  ['Release notes draft', 360],
].map(([title, minutes], i) => ({
  id: `c${i}`,
  title: String(title),
  model: null,
  messages: [],
  createdAt: NOW - 24 * 60 * MIN,
  updatedAt: NOW - Number(minutes) * MIN,
}))

/* The notice above the chat list's usage footer: a Claude Code session that a
   person started in a terminal, and whether to go on with it here. */
function ChatList({ width, narrow }: { width: number; narrow?: boolean }) {
  return (
    <div className="flex h-[560px] w-fit overflow-hidden rounded-lg border border-border">
      <PageSidebar style={{ width }}>
        <ConversationSidebar
          conversations={CHATS}
          activeId="c0"
          narrow={narrow}
          onCreate={fn()}
          onSelect={fn()}
          onRename={fn()}
          onRemove={fn()}
          notice={<TerminalSessionsNotice narrow={narrow} onOpened={fn()} />}
        />
      </PageSidebar>
    </div>
  )
}

function seed(next: Partial<TerminalSessions>) {
  setChatCapabilitiesForTests({ harnessRetry: true, tmuxAccounts: true })
  seedClaudeAccountsForTests({ usage: usageFixture(NOW, {}) })
  seedProviderQuotasForTests([])
  seedTerminalSessionsForTests({ ask: true, ...next })
  return () => {
    setChatCapabilitiesForTests(null)
    seedClaudeAccountsForTests(null)
    seedProviderQuotasForTests(null)
    seedTerminalSessionsForTests(null)
  }
}

const meta = {
  title: 'Chat/TerminalSessionsNotice',
  component: ChatList,
  args: { width: 260 },
  parameters: { layout: 'padded' },
} satisfies Meta<typeof ChatList>

export default meta
type Story = StoryObj<typeof meta>

export const One: Story = { beforeEach: () => seed({ sessions: [LOGIN] }) }

export const Several: Story = {
  args: { width: 300 },
  beforeEach: () => seed({ sessions: [LOGIN, EXPORT, BUILD] }),
}

/** The chat is being made. */
export const Opening: Story = {
  beforeEach: () => seed({ sessions: [LOGIN], continuing: LOGIN }),
}

export const OpeningOneOfSeveral: Story = {
  args: { width: 300 },
  beforeEach: () =>
    seed({ sessions: [LOGIN, EXPORT, BUILD], continuing: EXPORT }),
}

export const Failed: Story = {
  beforeEach: () =>
    seed({
      sessions: [LOGIN],
      failed: {
        session: LOGIN,
        reason:
          'Claude Code did not say whether this session runs in the background.',
      },
    }),
}

/** The list as a phone shows it. */
export const Phone: Story = {
  args: { width: 390, narrow: true },
  beforeEach: () => seed({ sessions: [LOGIN] }),
}

/** With the chat list hidden: a marked button, and the question from it. */
export const ListHidden: Story = {
  beforeEach: () => seed({ sessions: [LOGIN] }),
  render: () => (
    <div className="flex h-60 w-96 rounded-lg border border-border bg-background">
      <div className="flex w-12 flex-col items-center border-r border-border bg-sidebar py-2">
        <TerminalSessionsButton side="right" onOpened={fn()} />
      </div>
    </div>
  ),
  play: async ({ canvasElement }) => {
    await userEvent.click(within(canvasElement).getByRole('button'))
  },
}
