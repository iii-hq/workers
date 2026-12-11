import type { Meta, StoryObj } from '@storybook/react-vite'
import { useArgs } from 'storybook/preview-api'
import { fn } from 'storybook/test'
import {
  DATA_ARG_TYPES,
  type DataCase,
  DataToggle,
} from '@/stories/break-ui/DataToggle'
import './conversation-design.css'
import { QueuedStrip, type QueuedStripRow } from './QueuedStrip'

/* break-ui stress harness for the queued-messages strip (Storybook only).
   Rows are what ChatView hands it: the draft's raw `content` (mention
   tokens and all, `@fn(…)` / `#file(…)`), or "(attachments only)" for a
   message with no text. No cap on the queue was found in the harness. */

const DEMO: QueuedStripRow[] = [
  { id: 'q1', text: 'Can you run the task for 2 min and report back' },
  { id: 'q2', text: 'Review the changes and fix the bugs' },
]

const PASTED_LOG = [
  'This still fails on CI after the retry change, full log below:',
  '',
  'FAIL src/lib/backend/projects.test.ts > parseProjectError > maps name_taken',
  'AssertionError: expected "A project named “acme-web” already exists" to equal "A project named “ACME-WEB” already exists"',
  ...Array.from(
    { length: 24 },
    (_, i) =>
      `    at Object.<anonymous> (src/lib/backend/projects.test.ts:${120 + i}:${7 + (i % 5)})`,
  ),
].join('\n')

const WORST: QueuedStripRow[] = [
  // A pasted multi-line log, ~2,000 characters.
  { id: 'w1', text: PASTED_LOG },
  // One unbreakable URL.
  {
    id: 'w2',
    text: 'https://example.com/workspaces/acme/projects/q3-launch/docs/9f8e7d6c5b4a?tab=comments&filter=unresolved',
  },
  // The draft's serialized mentions, as `content` carries them.
  {
    id: 'w3',
    text: 'explain #file(src/components/chat/Composer.tsx:12-40) and @fn(engine::echo) to bartholomew.fitzgerald@northwind-industries-holdings.example.com',
  },
  { id: 'w4', text: '(attachments only)' },
  { id: 'w5', text: 'ok' },
  { id: 'w6', text: 'لطفاً تست‌ها را دوباره اجرا کن و نتیجه را بگو' },
  {
    id: 'w7',
    text: '👩🏽‍💻 ship it once **all** checks pass & `pnpm test` is green',
  },
  {
    id: 'w8',
    text: 'Đặng Thị Ngọc Hân asked: dùng bản nháp nào cho báo cáo quý?',
  },
  {
    id: 'w9',
    text: '顧客ポータルのログイン不具合を調査して、原因と修正方針をまとめてください',
  },
  { id: 'w10', text: '   leading spaces and a trailing newline\n' },
  { id: 'w11', text: 'Benachrichtigungseinstellungsüberarbeitung' },
  { id: 'w12', text: 'and also update the changelog' },
]

const ONE: QueuedStripRow[] = [{ id: 'o1', text: 'J' }]

const HUGE: QueuedStripRow[] = Array.from({ length: 1_000 }, (_, i) => ({
  id: `h${i}`,
  text: `${DEMO[i % 2].text} (${i + 1})`,
}))

const ROWS: Record<DataCase, QueuedStripRow[]> = {
  demo: DEMO,
  worst: WORST,
  empty: [],
  one: ONE,
  huge: HUGE,
}

interface Args {
  data: DataCase
  width: number
  draining: boolean
  hint: 'browse' | 'editing' | null
}

/** The strip as ChatView stacks it: above the composer's tray and card. */
function QueuedFrame({ data, width, draining, hint }: Args) {
  const rows = ROWS[data]
  return (
    <div className="mx-auto p-8 font-inter" style={{ width }}>
      {/* ChatView mounts the strip only while a row is waiting. */}
      {rows.length > 0 ? (
        <QueuedStrip
          rows={rows}
          draining={draining}
          canEdit={() => true}
          canRemove={() => true}
          canMove={() => true}
          onEdit={fn()}
          onRemove={fn()}
          onMove={fn()}
          hint={hint}
        />
      ) : null}
      <div className="composer-shell relative">
        <div className="composer-tray flex min-w-0 items-center gap-2 px-2 text-sm text-ink-faint">
          template
        </div>
        <div className="composer-card relative h-28" />
      </div>
    </div>
  )
}

const meta = {
  title: 'Chat/QueuedStrip/Worst case',
  parameters: { layout: 'fullscreen' },
  args: { data: 'demo', width: 760, draining: false, hint: 'browse' },
  argTypes: {
    ...DATA_ARG_TYPES,
    width: { control: { type: 'range', min: 320, max: 1200, step: 10 } },
    hint: { control: 'inline-radio', options: ['browse', 'editing', null] },
  },
  render: (args) => <QueuedFrame {...(args as Args)} />,
} satisfies Meta<Args>

export default meta
type Story = StoryObj<typeof meta>

/** Flip Demo data / Worst case / Empty / One / 1,000 rows at the bottom. */
export const Toggle: Story = {
  render: function Render(args) {
    const [, updateArgs] = useArgs<Args>()
    return (
      <>
        <QueuedFrame {...args} />
        <DataToggle
          value={args.data}
          onChange={(data) => updateArgs({ data })}
        />
      </>
    )
  },
}

export const Demo: Story = { args: { data: 'demo' } }
export const WorstCase: Story = { args: { data: 'worst' } }
export const WorstCaseDelivering: Story = {
  name: 'Worst case (delivering)',
  args: { data: 'worst', draining: true, hint: null },
}
export const Empty: Story = { args: { data: 'empty' } }
export const One: Story = { args: { data: 'one' } }
export const Rows1000: Story = {
  name: '1,000 rows',
  args: { data: 'huge' },
}
