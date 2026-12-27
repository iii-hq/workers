import type { Meta, StoryObj } from '@storybook/react-vite'
import { useArgs } from 'storybook/preview-api'
import { fn } from 'storybook/test'
import { PageSidebar } from '@/components/ui/PageChrome'
import type { ChatProject } from '@/lib/backend/projects'
import {
  DATA_ARG_TYPES,
  type DataCase,
  DataToggle,
} from '@/stories/break-ui/DataToggle'
import type { Conversation } from '@/types/chat'
import { ConversationSidebar } from './ConversationSidebar'

/* break-ui stress harness for the chat list (Storybook only). The demo is
   the Acme fixture of `Chat/Projects`; the other cases are the realistic
   worst the engine accepts: project names at PROJECT_NAME_MAX (40), agent
   titles at MAX_TITLE_CHARS (60, harness/src/description.rs), a derived
   title cut at 60 with "…" (deriveTitle), an untitled session falling back
   to its id (conversationFromMeta), every count past 1,000. */

const NOW = Date.now()
const MIN = 60_000
const HOUR = 60 * MIN
const DAY = 24 * HOUR

function chat(
  partial: Partial<Conversation> & { id: string; title: string },
): Conversation {
  return {
    model: null,
    messages: [],
    createdAt: NOW - HOUR,
    updatedAt: NOW - HOUR,
    ...partial,
  }
}

function project(
  partial: Partial<ChatProject> & Pick<ChatProject, 'id' | 'name'>,
): ChatProject {
  return {
    color: 'blue',
    folders: [`/home/me/work/${partial.id}`],
    created_at_ms: NOW - 30 * DAY,
    updated_at_ms: NOW - 30 * DAY,
    ...partial,
  }
}

/* ── Demo: the Acme fixture, as Chat/Projects renders it ────────────── */

const ACME = project({
  id: 'prj_acme_web',
  name: 'acme-web',
  folders: [
    '/home/me/work/acme/web',
    '/home/me/work/acme/api',
    '/home/me/work/acme/infra',
  ],
})
const BILLING = project({
  id: 'prj_billing',
  name: 'billing-api',
  color: 'purple',
})
const MOBILE = project({ id: 'prj_mobile', name: 'mobile', color: 'teal' })

const DEMO_CHATS: Conversation[] = [
  chat({
    id: 'webhooks',
    title: 'Webhook retries',
    projectId: ACME.id,
    status: 'working',
    updatedAt: NOW - 2 * MIN,
  }),
  chat({
    id: 'flaky',
    title: 'Flaky e2e on CI',
    projectId: ACME.id,
    status: 'done',
    statusReason: 'awaiting answer',
    updatedAt: NOW - HOUR,
  }),
  chat({
    id: 'checkout',
    title: 'Checkout copy pass',
    projectId: ACME.id,
    updatedAt: NOW - 3 * HOUR,
  }),
  chat({
    id: 'infra',
    title: 'Terraform drift',
    projectId: ACME.id,
    updatedAt: NOW - 5 * HOUR,
  }),
  chat({
    id: 'invoices',
    title: 'Invoice rounding',
    projectId: BILLING.id,
    updatedAt: NOW - 6 * HOUR,
  }),
  chat({
    id: 'webhooks-research',
    title: 'Research retry libraries',
    parentId: 'webhooks',
    projectId: ACME.id,
    status: 'done',
    spawnedBy: 'agent',
    updatedAt: NOW - 3 * MIN,
  }),
  chat({
    id: 'webhooks-tests',
    title: 'Write retry tests',
    parentId: 'webhooks',
    projectId: ACME.id,
    status: 'done',
    spawnedBy: 'agent',
    updatedAt: NOW - 4 * MIN,
  }),
  chat({
    id: 'regex',
    title: 'Regex for log lines',
    updatedAt: NOW - 30 * HOUR,
  }),
]

/* ── Worst case: one dataset, failures spread across the first rows ─── */

// 40 characters, no spaces: the longest name the engine takes.
const P_UNBREAKABLE = project({
  id: 'prj_gateway',
  name: 'northwind-industries-billing-api-gateway',
  // PROJECT_FOLDERS_MAX is 20: the header's tooltip lists every one.
  folders: Array.from(
    { length: 20 },
    (_, i) =>
      `/Users/aleksandra.wisniewska-kowalczyk/work/northwind/services/billing-${i + 1}`,
  ),
})
const P_DIACRITICS = project({
  id: 'prj_audit',
  name: 'Wiśniewska-Kowalczyk onboarding audit',
  color: 'rose',
})
const P_CJK = project({
  id: 'prj_portal',
  name: '顧客ポータル再設計プロジェクト',
  color: 'amber',
})
const P_EMOJI = project({ id: 'prj_fox', name: '🦊 Fox Labs', color: 'coral' })
// Created, never used: the "No conversations yet" row.
const P_EMPTY = project({
  id: 'prj_quarter',
  name: 'Đặng Thị Ngọc Hân – Q3 doanh thu',
  color: 'matcha',
})
// The project everything lands in: 1,284 chats behind "N more".
const P_HUGE = project({ id: 'prj_monorepo', name: 'monorepo', color: 'teal' })
const P_TWO_LETTERS = project({ id: 'prj_ui', name: 'ui', color: 'orchid' })

const WORST_PROJECTS = [
  P_UNBREAKABLE,
  P_DIACRITICS,
  P_CJK,
  P_EMOJI,
  P_EMPTY,
  P_HUGE,
  P_TWO_LETTERS,
]

const TASKS = [
  'Webhook retries',
  'Flaky e2e on CI',
  'Checkout copy pass',
  'Terraform drift',
  'Invoice rounding',
  'Regex for log lines',
  'Port the parser to Rust',
  'Billing webhook backoff',
  'Release notes draft',
  'Refactor the auth hooks',
]

function many(
  count: number,
  prefix: string,
  extra: Partial<Conversation> = {},
): Conversation[] {
  return Array.from({ length: count }, (_, i) =>
    chat({
      id: `${prefix}-${i}`,
      title: `${TASKS[i % TASKS.length]} #${i + 1}`,
      updatedAt: NOW - (i + 1) * 37 * MIN,
      ...extra,
    }),
  )
}

const WORST_PARENT = 'w-parent'

const WORST_CHATS: Conversation[] = [
  // Row 1 — the open chat: a 60-character agent title, working.
  chat({
    id: WORST_PARENT,
    title: 'Wire Wiśniewska-Kowalczyk’s billing export into the CI matrix',
    titleBy: 'agent',
    projectId: P_UNBREAKABLE.id,
    status: 'working',
    statusReason: 'running tools',
    updatedAt: NOW - 20_000,
  }),
  // Its sub-agents: three live (one nested two deep), 137 finished.
  chat({
    id: 'w-sub-live-1',
    // Spawn names are cut at 48 characters (harness/src/subagent.rs).
    title:
      'KAN-1284 · bartholomew.fitzgerald@northwind-industries-holdings.example.com'.slice(
        0,
        48,
      ),
    parentId: WORST_PARENT,
    projectId: P_UNBREAKABLE.id,
    status: 'working',
    spawnedBy: 'agent',
    updatedAt: NOW - MIN,
  }),
  chat({
    id: 'w-sub-live-2',
    title: 'Benachrichtigungseinstellungsüberarbeitung',
    parentId: 'w-sub-live-1',
    projectId: P_UNBREAKABLE.id,
    status: 'working',
    spawnedBy: 'agent',
    updatedAt: NOW - 2 * MIN,
  }),
  chat({
    id: 'w-sub-live-3',
    title: 'J',
    parentId: 'w-sub-live-2',
    projectId: P_UNBREAKABLE.id,
    status: 'done',
    statusReason: 'awaiting answer',
    spawnedBy: 'agent',
    updatedAt: NOW - 3 * MIN,
  }),
  ...many(137, 'w-sub-done', {
    parentId: WORST_PARENT,
    projectId: P_UNBREAKABLE.id,
    status: 'done',
    spawnedBy: 'agent',
  }),
  // Row 2 — a chat started by pasting a URL: deriveTitle cuts it at 60.
  chat({
    id: 'w-url',
    title: 'https://example.com/workspaces/acme/projects/q3-launch/docs/9f…',
    projectId: P_UNBREAKABLE.id,
    status: 'done',
    statusReason: 'awaiting answer',
    updatedAt: NOW - 59 * MIN,
  }),
  // Row 3 — an untitled session: the list falls back to its id.
  chat({
    id: '9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f',
    title: '9f8e7d6c-5b4a-4c3d-8e2f-1a0b9c8d7e6f',
    projectId: P_UNBREAKABLE.id,
    kind: 'e2e',
    updatedAt: NOW - 23 * HOUR,
  }),
  chat({
    id: 'w-hi',
    title: 'hi',
    projectId: P_UNBREAKABLE.id,
    updatedAt: NOW - 13 * DAY,
  }),
  // RTL, then a ZWJ emoji lead, under a name with diacritics.
  chat({
    id: 'w-rtl',
    title: 'مراجعة طلب الدمج للوحة التحكم الجديدة قبل الإصدار',
    projectId: P_DIACRITICS.id,
    status: 'error',
    statusReason: 'model unavailable',
    updatedAt: NOW - 8 * 7 * DAY,
  }),
  chat({
    id: 'w-zwj',
    title: '👩🏽‍💻 Priya’s onboarding checklist for the platform team',
    projectId: P_DIACRITICS.id,
    updatedAt: NOW - 11 * 30 * DAY,
  }),
  chat({
    id: 'w-cjk',
    title: '顧客ポータルのログイン不具合を調査して修正する',
    projectId: P_CJK.id,
    updatedAt: NOW - 2 * HOUR,
  }),
  chat({
    id: 'w-fox',
    title: '🦊 Nightly changelog digest',
    projectId: P_EMOJI.id,
    kind: 'automation',
    updatedAt: NOW - 9 * HOUR,
  }),
  ...many(1_284, 'w-huge', { projectId: P_HUGE.id }),
  chat({
    id: 'w-ui',
    title: 'Fix `<Select>` & **bold** labels rendering as &amp;',
    projectId: P_TWO_LETTERS.id,
    updatedAt: NOW - 3 * 365 * DAY,
  }),
  // No project: a pinned long one, clock skew, a 3-year-old chat.
  chat({
    id: 'w-pinned',
    title: 'Christopher Alexander Montgomery III — contract renewal notes',
    titleManual: true,
    updatedAt: NOW - 4 * DAY,
  }),
  chat({
    id: 'w-future',
    title: 'Đặng Thị Ngọc Hân – báo cáo doanh thu quý ba',
    // A server clock a few minutes ahead of this one.
    updatedAt: NOW + 5 * MIN,
  }),
  chat({
    id: 'w-old',
    title: 'Seán O’Brien-Ó Súilleabháin',
    updatedAt: NOW - 3 * 365 * DAY,
  }),
]

const WORST_UNSEEN: ReadonlySet<string> = new Set(['w-cjk', 'w-old'])

/* ── One: every count at exactly 1 ──────────────────────────────────── */

const ONE_PROJECT = project({ id: 'prj_one', name: 'acme-web' })
const ONE_CHATS: Conversation[] = [
  ...many(4, 'one', { projectId: ONE_PROJECT.id }),
  chat({
    id: 'one-sub',
    title: 'Research retry libraries',
    parentId: 'one-0',
    projectId: ONE_PROJECT.id,
    status: 'done',
    spawnedBy: 'agent',
    updatedAt: NOW - MIN,
  }),
  chat({ id: 'one-loose', title: 'Regex for log lines' }),
]

/* ── 1,000 rows: an unprojected list long enough to scroll ─────────── */

const HUGE_CHATS: Conversation[] = many(1_000, 'huge')

const CASES: Record<
  DataCase,
  {
    conversations: Conversation[]
    projects?: ChatProject[]
    activeId: string | null
    pinned?: string[]
    unseen?: ReadonlySet<string>
    allKinds?: boolean
  }
> = {
  demo: {
    conversations: DEMO_CHATS,
    projects: [ACME, BILLING, MOBILE],
    activeId: 'webhooks',
  },
  worst: {
    conversations: WORST_CHATS,
    projects: WORST_PROJECTS,
    activeId: WORST_PARENT,
    pinned: ['w-pinned'],
    unseen: WORST_UNSEEN,
    allKinds: true,
  },
  empty: { conversations: [], projects: [], activeId: null },
  one: {
    conversations: ONE_CHATS,
    projects: [ONE_PROJECT],
    activeId: 'one-0',
  },
  huge: { conversations: HUGE_CHATS, projects: [], activeId: 'huge-0' },
}

const VIEW_KEYS = [
  'iii-chat-arrangement',
  'iii-chat-grouping',
  'iii-chat-grouping-chosen',
  'iii-chat-groups-collapsed',
  'iii-chat-list-view',
  'iii-chat-pinned',
  'iii-chat-tree-collapsed',
  'iii-chat-tree-inactive-shown',
]

/** Start every case from a fresh device: no pins, folds or view choice. */
function resetView(data: DataCase) {
  for (const key of VIEW_KEYS) localStorage.removeItem(key)
  const c = CASES[data]
  if (c.pinned)
    localStorage.setItem('iii-chat-pinned', JSON.stringify(c.pinned))
  if (c.allKinds) {
    // The Type filter admits machine-made chats, so their tags show.
    localStorage.setItem('iii-chat-grouping-chosen', '1')
    localStorage.setItem(
      'iii-chat-list-view',
      JSON.stringify({
        kinds: ['user', 'automation', 'e2e'],
        grouping: 'project',
        sort: 'updated',
      }),
    )
  }
}

interface Args {
  data: DataCase
  width: number
  narrow: boolean
}

function SidebarCase({ data, width, narrow }: Args) {
  const c = CASES[data]
  return (
    <div className="flex h-[760px] overflow-hidden border border-edge">
      <PageSidebar style={{ width }} narrow={narrow}>
        <ConversationSidebar
          // A new case is a new device: remount so local state starts over.
          key={`${data}:${narrow}`}
          conversations={c.conversations}
          activeId={c.activeId}
          narrow={narrow}
          toggleGutter={narrow ? undefined : 'right'}
          chatProjects={c.projects}
          finishedUnseen={c.unseen}
          onCreate={fn()}
          onNewProject={fn()}
          onAddProject={fn()}
          onImport={fn()}
          onCreateInProject={fn()}
          onEditProject={fn()}
          onSaveDetails={async () => {}}
          onMoveToProject={async () => {}}
          agentSwitch
          onSelect={fn()}
          onRename={fn()}
          onRemove={fn()}
        />
      </PageSidebar>
    </div>
  )
}

const meta = {
  title: 'Chat/ConversationSidebar/Worst case',
  parameters: { layout: 'padded' },
  args: { data: 'demo', width: 220, narrow: false },
  argTypes: {
    ...DATA_ARG_TYPES,
    // ChatPanel's PageSidebar: 220 default, 160 min, 420 max.
    width: { control: { type: 'range', min: 160, max: 420, step: 4 } },
  },
  beforeEach: ({ args }) => {
    resetView((args as Args).data)
  },
  render: (args) => <SidebarCase {...(args as Args)} />,
} satisfies Meta<Args>

export default meta
type Story = StoryObj<typeof meta>

/** Flip Demo data / Worst case / Empty / One / 1,000 rows at the bottom. */
export const Toggle: Story = {
  render: function Render(args) {
    const [, updateArgs] = useArgs<Args>()
    return (
      <>
        <SidebarCase {...args} />
        <DataToggle
          value={args.data}
          onChange={(data) => {
            resetView(data)
            updateArgs({ data })
          }}
        />
      </>
    )
  },
}

export const Demo: Story = { args: { data: 'demo' } }
export const WorstCase: Story = { args: { data: 'worst' } }
export const Empty: Story = { args: { data: 'empty' } }
export const One: Story = { args: { data: 'one' } }
export const Rows1000: Story = {
  name: '1,000 rows',
  args: { data: 'huge' },
}
