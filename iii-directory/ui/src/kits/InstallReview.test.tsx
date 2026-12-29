// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { PlanRecord } from './api'
import { InstallReview } from './InstallReview'
import type { PlanFile } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const Null = () => null
  const childrenOnly = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    Button: 'button',
    Eyebrow: 'div',
    Badge: 'span',
    StatusPanel: childrenOnly,
    Card: childrenOnly,
    FileDiff: Null,
    Dialog: Null,
    DialogContent: Null,
    DialogTitle: Null,
    DialogDescription: Null,
    MarkdownPreview: Null,
    Tabs: Null,
    TabsList: Null,
    TabsTrigger: Null,
    TabsContent: Null,
    Skeleton: 'span',
    SegmentedControl: (p: {
      value: string
      options: { value: string; label: string }[]
      onChange: (v: string) => void
    }) => (
      <>
        {p.options.map((o) => (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={o.value === p.value}
            onClick={() => p.onChange(o.value)}
          >
            {o.label}
          </button>
        ))}
      </>
    ),
  }
})

const mine: PlanFile = {
  path: 'agents/researcher.md',
  source: 'agents/researcher.md',
  kind: 'agent',
  id: 'researcher',
  change: 'added',
  local: 'occupied',
  collision: { owner: 'local' },
  default: null,
  options: ['overwrite', 'keep'],
}
const record = {
  plan: {
    plan_id: 'p1',
    kind: 'install',
    kit: 'acme/team',
    from: null,
    to: '1.0.0',
    requested: 'latest',
    major: false,
    registry_url: '',
    workers: [],
    files: [mine],
    capabilities: {},
    functions: [],
    warnings: [],
    blocking: [],
    counts: { agents: 1, decisions_required: 1 },
    created_at: '',
    expires_at: new Date(0).toISOString(),
    review: '',
  },
} as unknown as PlanRecord

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('installs only once the person chose what happens to their file', async () => {
  const call = vi.fn(async () => ({ status: 'applied', kit: 'acme/team', message: 'Installed' }))
  const host = { iii: { call, on: () => () => {}, observe: () => () => {} } } as unknown as Host
  act(() =>
    root.render(
      <InstallReview host={host} record={record} onBack={() => {}} onDiscard={() => {}} onReplanned={() => {}} />,
    ),
  )
  const button = (label: string) =>
    [...document.querySelectorAll('button')].find((b) => b.textContent?.trim() === label) as HTMLButtonElement
  expect(document.body.textContent).toContain('1 existing profile in the way: replace it or keep it?')
  expect(document.querySelectorAll('[aria-checked="true"]')).toHaveLength(0)
  expect(button('Install · 1 choice left').disabled).toBe(true)

  act(() => button('Keep the current one').click())
  expect(document.querySelectorAll('[aria-checked="true"]')).toHaveLength(1)
  await act(async () => button('Install').click())
  expect(call).toHaveBeenCalledWith(
    'directory::kits::apply',
    expect.objectContaining({ plan_id: 'p1', decisions: { 'agents/researcher.md': 'keep' } }),
    expect.anything(),
  )
})
