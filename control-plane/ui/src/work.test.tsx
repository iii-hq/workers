// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { WorkSnapshot } from './api'
import type { ActivitySummary, AttentionItem, Heavy } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const button = ({ variant: _v, size: _s, label, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: string; size?: string; label?: string }) => <button aria-label={label} {...p} />
  const names = 'Avatar Checkbox Dialog DialogContent DialogDescription DialogTitle DropdownMenu DropdownMenuContent DropdownMenuItem DropdownMenuLabel DropdownMenuRadioGroup DropdownMenuRadioItem DropdownMenuSeparator DropdownMenuTrigger EmptyState Input Markdown Popover PopoverContent PopoverTrigger SegmentedControl Select ShadcnTextarea Skeleton StatusDot StatusPanel Switch BottomSheet BottomSheetContent BottomSheetDescription BottomSheetTitle Chip Eyebrow Toolbar'.split(' ')
  return { ...Object.fromEntries(names.map((n) => [n, none])), Badge: box, Button: button, IconButton: button, useConfirm: () => ({ confirm: async () => true, dialog: null }) }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String, formatBytes: String, formatRelative: String, formatDuration: String }))
vi.mock('@iii-dev/console-ui/hooks', () => ({ usePaneState: (_: string, v: unknown) => [v, () => undefined], useWorkerLive: () => ({ data: null }) }))
vi.mock('@iii-dev/native-ui-web/parts', () => ({ Meter: () => null, Avatar: () => null, Chart: () => null, Timestamp: () => null }))
import { Hand, type HandState } from './still'
import { NO_FILTERS, type Filters, WorkView } from './work'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const process = (id: string, cpu: number) =>
  ({ id, name: id, label: id, kind: 'shell.job', project_id: 'shop', parent_id: null, observed_state: 'running', management: 'managed', managed_by: 'iii', capabilities: ['stop'], ports: null, uses_ports: null, cpu_percent: cpu, rss_bytes: 1, attention_count: 0, started_at: id === 'sh' ? 1 : 2 }) as unknown as ActivitySummary
const hot = (a: ActivitySummary) => ({ activity_id: a.id, name: a.name, project_id: 'shop', cpu_percent: a.cpu_percent ?? 0, rss_bytes: 1, why: 'cpu', capabilities: ['stop'] }) as unknown as Heavy
const approval = (id: string) => ({ id, kind: 'approval', title: `${id} wants to deploy`, severity: 'warning', waits: true, state: 'open', activity_id: null, project_id: 'shop', created_at: 1, actions: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }] }) as unknown as AttentionItem

let root: Root
let box: HTMLElement
let closed: object[]
let showNew: ReturnType<typeof vi.fn<() => void>>
const none = () => undefined
const host = { iii: { call: async () => ({ items: closed }) } } as unknown as Host

async function draw(active: ActivitySummary[], { hand = false, filters = NO_FILTERS, attention = [] as AttentionItem[], round = 0 }: { hand?: boolean; filters?: Filters; attention?: AttentionItem[]; round?: number } = {}) {
  const snapshot = { active, completed: [], attention, together: [], openAttention: attention.length, projects: [{ id: 'shop', name: 'Shop' }], at: 10 } as unknown as WorkSnapshot
  const state: HandState = { on: hand, round, show: showNew }
  await act(async () =>
    root.render(
      <Hand.Provider value={state}>
        <WorkView
          snapshot={snapshot}
          summary={null}
          order={[]}
          machine={null}
          heavy={active.filter((a) => (a.cpu_percent ?? 0) > 90).map(hot)}
          perCore={null}
          handlers={{ host, onInspect: none, onResources: none, onPreview: none, onOpenChat: none, onChanged: none, onNewWork: none, onAssign: none, onAsk: none, onMessage: none, onOpen: none, onOpenTicket: none, onOpenPane: none } as never}
          filters={filters}
          onFilters={none}
          selectedId={null}
          onSelect={none}
          onOpenAttention={none}
          phone={false}
          started={{ items: [], leave: none, refresh: none }}
          onOpenConversation={none}
          messageHandlers={{} as never}
          messageRows={[]}
          schedules={null}
          scheduleCounts={null}
          groupBy="person"
          onGroupBy={none}
        />
      </Hand.Provider>,
    ),
  )
}
const rows = (kind: string) => [...box.querySelectorAll<HTMLElement>(`[data-key^="${kind}:"]`)].map((r) => r.dataset.key?.slice(kind.length + 1))
const rowText = (id: string) => box.querySelector(`[data-key="row:${id}"]`)?.textContent ?? ''
const byCpu: Filters = { ...NO_FILTERS, sort: 'cpu' }

beforeEach(() => {
  Element.prototype.scrollIntoView = none
  closed = []
  showNew = vi.fn()
  box = document.createElement('div')
  root = createRoot(box)
})
afterEach(() => act(() => root.unmount()))

it('the list by CPU keeps its order under a hand (D-136)', async () => {
  const now = [process('images', 180), process('sh', 60), process('new', 300)]
  await draw([process('sh', 100), process('images', 95)], { filters: byCpu })
  expect(rows('row')).toEqual(['sh', 'images'])
  await draw(now, { filters: byCpu, hand: true })
  expect(rows('row')).toEqual(['sh', 'images'])
  await draw(now, { filters: byCpu })
  expect(rows('row')).toEqual(['new', 'images', 'sh'])
})

it('in the tree what comes waits as a number, and what ends says so where it was', async () => {
  await draw([process('sh', 1), process('images', 2)], { hand: true })
  await draw([process('images', 2), process('new', 3)], { hand: true })
  expect(rows('row')).toEqual(['sh', 'images'])
  expect(rowText('sh')).toContain('Finished')
  const more = [...box.querySelectorAll('button')].find((b) => b.textContent === '+1 new')
  act(() => more?.click())
  expect(showNew).toHaveBeenCalled()
  await draw([process('images', 2), process('new', 3)], { hand: true, round: 1 })
  expect(rows('row')).toEqual(['images', 'new'])
})

it("a project's own row says how much waits for the person there, folded too (R17)", async () => {
  await draw([process('sh', 1)], { attention: [approval('first'), approval('second')] })
  const head = () => box.querySelector('.cp-wk-ph')
  expect(head()?.textContent).toContain('Shop2 need you')
  act(() => head()?.querySelector<HTMLElement>('.cp-wk-ph-t')?.click())
  expect(head()?.textContent).toContain('Shop2 need you')
  await draw([process('sh', 1)], { attention: [approval('first')] })
  expect(head()?.textContent).toContain('Shop1 needs you')
  await draw([process('sh', 1)])
  expect(head()?.querySelector('.cp-wk-needs-n')).toBeNull()
})

it('an approval that comes or closes moves no button of Needs you under a hand', async () => {
  const quiet = [process('sh', 1)]
  await draw(quiet, { attention: [approval('first'), approval('second')] })
  await draw(quiet, { attention: [approval('new'), approval('first'), approval('second')], hand: true })
  expect(rows('need')).toEqual(['first', 'second'])
  expect(box.querySelector('.cp-wk-needs-h')?.textContent).toBe('Needs you3+1 more')
  closed = [{ ...approval('first'), state: 'resolved' }]
  await draw(quiet, { attention: [approval('new'), approval('second')], hand: true })
  const list = [...(box.querySelector('.cp-wk-needs-b')?.children ?? [])].map((r) => r.textContent)
  expect(list).toHaveLength(2)
  expect(list[0]).toContain('no longer waits for you')
  await draw(quiet, { attention: [approval('new'), approval('second')] })
  expect(rows('need')).toEqual(['new', 'second'])
})
