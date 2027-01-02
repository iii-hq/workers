import type { Meta, StoryObj } from '@storybook/react-vite'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import {
  chatMentionViews,
  publishLiveMentionViews,
} from '@/lib/mentions/live-views'
import { mentionDeleted } from '@/lib/mentions/views'
import {
  ThreadRelationshipRow,
  type ThreadRelationshipRowProps,
} from './ThreadRelationshipRow'
import type { ThreadShell } from './threadRelationships'

const NOW = Date.now()
type Row = Pick<ThreadRelationshipRowProps, 'kind' | 'status'> &
  Pick<ThreadRelationshipRowProps, 'stopping' | 'onStop'> &
  Partial<ThreadShell> & { title: string }

/** Every state a row can be in, and the titles that break one. */
const ROWS: readonly Row[] = [
  { kind: 'parent', status: 'completed', title: 'Plan the 2.4 release' },
  { kind: 'fork', status: 'idle', title: 'Fix it with a token instead' },
  { kind: 'side', status: 'completed', title: 'Why five?', messageCount: 6 },
  {
    kind: 'subagent',
    status: 'running',
    title: 'Read the session code',
    name: 'Explore',
    onStop: () => {},
    startedAt: NOW - 75_000,
  },
  {
    kind: 'subagent',
    status: 'running',
    title: 'Being stopped',
    onStop: () => {},
    stopping: true,
  },
  { kind: 'subagent', status: 'running', title: 'Its turn was not read yet' },
  { kind: 'subagent', status: 'pending', title: 'About to start' },
  { kind: 'subagent', status: 'waiting', title: 'Asked a question' },
  {
    kind: 'subagent',
    status: 'completed',
    title: 'Write a failing test',
    startedAt: NOW - 14_000,
    completedAt: NOW,
  },
  { kind: 'subagent', status: 'failed', title: 'Compare with the old release' },
  { kind: 'subagent', status: 'interrupted', title: 'Stopped by somebody' },
  { kind: 'subagent', status: 'disconnected', title: 'Out of reach' },
  {
    kind: 'subagent',
    status: 'completed',
    title:
      'Investigate why the nightly release smoke test keeps timing out on every second run',
    name: 'A long name for a short job',
  },
  { kind: 'subagent', status: 'running', title: 'مراجعة صفحة الإعدادات' },
]

const meta: Meta<typeof ThreadRelationshipRow> = {
  title: 'Chat/Related chat rows',
  component: ThreadRelationshipRow,
  beforeEach: () => {
    publishLiveMentionViews(
      'session',
      chatMentionViews([{ id: 'gone', title: 'Old release plan' }]),
    )
    mentionDeleted('session', 'gone')
    publishLiveMentionViews('session', new Map())
  },
}
export default meta

export const EveryState: StoryObj<typeof ThreadRelationshipRow> = {
  render: () => (
    <div className="flex w-80 flex-col rounded-lg border border-card-edge bg-card p-1.5">
      {ROWS.map(({ kind, status, stopping, onStop, ...thread }, index) => (
        <ThreadRelationshipRow
          key={thread.title}
          threadId={`row-${index}`}
          kind={kind}
          status={status}
          thread={{
            id: `row-${index}`,
            status: status ?? 'idle',
            createdAt: null,
            updatedAt: null,
            startedAt: null,
            completedAt: null,
            lineage: {
              parentThreadId: 'main',
              relationshipToParent: kind === 'subagent' ? 'subagent' : 'fork',
            },
            ...thread,
          }}
          harness={BUILT_IN_HARNESS}
          onOpen={() => {}}
          onStop={onStop}
          stopping={stopping}
        />
      ))}
      <ThreadRelationshipRow
        threadId="gone"
        kind="parent"
        status={null}
        thread={null}
        onOpen={() => {}}
      />
    </div>
  ),
}
