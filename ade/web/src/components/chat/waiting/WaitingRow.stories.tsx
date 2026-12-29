import type { Meta, StoryObj } from '@storybook/react-vite'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'
import type { Message } from '@/types/chat'
import { MessageList } from '../MessageList'
import { WaitingRow, type WaitingRowProps } from './WaitingRow'
import type { WaitingEntry } from './waiting-list'

const ago = (seconds: number) => Date.now() - seconds * 1_000

const chat: Message[] = [
  {
    id: 'u1',
    role: 'user',
    content: 'Check the import and tell me what breaks.',
    createdAt: ago(300),
  },
  {
    id: 'a1',
    role: 'assistant',
    content:
      'I split it up: one sub-agent reads the old files, another the tests, and the build runs beside them. I go on as soon as they are done.',
    createdAt: ago(200),
  } as Message,
]

const entry = (more: Partial<WaitingEntry>): WaitingEntry => ({
  id: 'command:b1',
  kind: 'command',
  state: 'waiting',
  canStop: true,
  askFirst: false,
  needsPerson: false,
  ...more,
})
const build = entry({ title: 'Build the import', sinceMs: ago(74) })
const files = entry({
  id: 'agent:c1',
  kind: 'subagent',
  title: 'Read the old files',
  sinceMs: ago(131),
  sessionId: 'c1',
})
const tests = entry({
  id: 'agent:c2',
  kind: 'subagent',
  title: 'Read the tests',
  sinceMs: ago(96),
  sessionId: 'c2',
})
const vite = entry({
  id: 'command:v',
  kind: 'server',
  state: 'running',
  title: 'vite',
  sinceMs: ago(4_210),
})

function AtTheEnd({
  entries,
  unknown = [],
  ...more
}: {
  entries: WaitingEntry[]
  unknown?: string[]
} & Partial<WaitingRowProps>) {
  return (
    <div className="flex h-96 flex-col bg-bg">
      <MessageList
        messages={chat}
        isThinking={false}
        now={
          <WaitingRow
            conversationId="s1"
            waiting={{
              list: { entries, unknown, skewMs: 0 },
              stopping: new Set(),
              stopError: null,
              unread: false,
              lostCommands: false,
              readAgain: async () => {},
              stop: async () => undefined,
            }}
            limit={null}
            running={false}
            readOnly={false}
            onOpenSession={() => {}}
            {...more}
          />
        }
      />
    </div>
  )
}

const meta = {
  title: 'Chat/WaitingRow',
  parameters: { layout: 'fullscreen' },
} satisfies Meta
export default meta
type Story = StoryObj

export const One: Story = {
  name: 'one command',
  render: () => <AtTheEnd entries={[build]} />,
}

export const Several: Story = {
  name: 'several, and a server beside them',
  render: () => <AtTheEnd entries={[files, tests, build, vite]} />,
}

export const OnlyRunning: Story = {
  name: 'a server only runs along',
  render: () => <AtTheEnd entries={[vite]} />,
}

export const WaitingOnYou: Story = {
  name: 'something only the person can do',
  render: () => (
    <AtTheEnd
      onAnswer={() => {}}
      entries={[
        entry({
          id: 'ny_w_2_s1.waits',
          kind: 'action',
          state: 'needs_you',
          title: 'Wake the Mac',
          sessionId: 's1',
          canStop: false,
        }),
        entry({
          id: 'observer:t',
          kind: 'timer',
          title: 'see whether it answers',
          untilMs: ago(-240),
          needsPerson: true,
        }),
        build,
      ]}
    />
  ),
}

export const NeedsYou: Story = {
  name: 'a sub-agent asks',
  render: () => (
    <AtTheEnd
      entries={[
        entry({
          id: 'q',
          kind: 'question',
          state: 'needs_you',
          title: 'Which folder holds the old import?',
          sessionId: 'c1',
        }),
        tests,
      ]}
    />
  ),
}

const limit: LimitWaitEntry = {
  line: 'Usage limit reached. Carries on at 23:00',
  waits: true,
  untilMs: 1,
  actions: [
    { action: 'dont-wait', label: "Don't wait" },
    { action: 'try-now', label: 'Try now' },
  ],
  busy: false,
  error: null,
  press: async () => {},
}

export const AtItsLimit: Story = {
  name: 'at the usage limit',
  render: () => <AtTheEnd entries={[]} limit={limit} />,
}

export const AtItsLimitTomorrow: Story = {
  name: 'at the usage limit, the long one',
  render: () => (
    <AtTheEnd
      entries={[]}
      limit={{
        ...limit,
        line: 'Usage limit reached. Back tomorrow at 09:00',
        waits: false,
        actions: [
          { action: 'carry-on', label: 'Carry on tomorrow 09:00' },
          { action: 'try-now', label: 'Try now' },
        ],
        error: 'The harness did not answer. Press again.',
      }}
    />
  ),
}

export const Trouble: Story = {
  name: 'stuck, and something could not be checked',
  render: () => (
    <AtTheEnd
      entries={[
        entry({
          id: 'observer:o',
          kind: 'observer',
          state: 'stuck',
          title: 'the import has finished',
          sinceMs: ago(7_300),
        }),
      ]}
      unknown={['commands']}
    />
  ),
}
