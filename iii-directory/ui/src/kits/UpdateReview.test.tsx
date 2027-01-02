// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { PlanRecord } from './api'
import { UpdateReview } from './UpdateReview'

vi.mock('@iii-dev/console-ui', () => {
  const Null = () => null
  const childrenOnly = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    Badge: childrenOnly,
    Button: 'button',
    Checkbox: Null,
    Eyebrow: childrenOnly,
    MarkdownPreview: Null,
    SegmentedControl: Null,
    StatusPanel: Null,
    Tabs: childrenOnly,
    TabsContent: childrenOnly,
    TabsList: Null,
    TabsTrigger: Null,
    Card: childrenOnly,
    MetaRow: Null,
    Skeleton: Null,
    useConfirm: () => ({}),
    FileDiff: ({
      newFile,
      edit,
      onChange,
    }: {
      newFile: { contents: string }
      edit?: boolean
      onChange?: (text: string) => void
    }) =>
      edit ? (
        <button type="button" data-result={newFile.contents} onClick={() => onChange?.(`${newFile.contents}!`)} />
      ) : null,
  }
})

vi.mock('./run', () => ({
  RunDone: () => null,
  RunProgress: () => null,
  useApplyRun: () => ({ phase: { kind: 'idle' }, run: () => {}, reset: () => {} }),
}))

const file = (path: string) => ({
  path,
  source: path,
  kind: 'skill',
  id: path,
  change: 'modified',
  local: 'edited',
  merge: 'conflicts',
  default: null,
  options: ['merged', 'keep', 'theirs'],
})
const [one, two] = ['skills/one/SKILL.md', 'skills/two/SKILL.md']
const record = {
  plan: {
    plan_id: 'p',
    kind: 'update',
    kit: 'quay/tide',
    from: '1.0.0',
    to: '1.1.0',
    major: false,
    workers: [],
    functions: [],
    files: [file(one), file(two)],
    capabilities: {},
    warnings: [],
    blocking: [],
    counts: { unchanged: 0 },
  },
  contents: { blobs: {}, ours: {}, merged: { [one]: 'text of one', [two]: 'text of two' } },
} as unknown as PlanRecord

let root: Root
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  const nothing = () => {}
  await act(async () =>
    root.render(
      <UpdateReview
        host={{} as Host}
        record={record}
        onBack={nothing}
        onDiscard={nothing}
        onReplanned={nothing}
        onOpenProfile={nothing}
        onIgnore={nothing}
      />,
    ),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

const result = () => document.querySelector<HTMLElement>('[data-result]')
const open = (at: number) =>
  act(async () => document.querySelectorAll<HTMLElement>('.dir-ui-kit-pr-row-main')[at].click())

it('shows and saves the text of the conflict that is open, not of the one before', async () => {
  expect(result()?.dataset.result).toBe('text of one')
  await act(async () => result()?.click())
  await open(1)
  expect(result()?.dataset.result).toBe('text of two')
  await act(async () => result()?.click())
  await open(0)
  // What was typed there is kept.
  expect(result()?.dataset.result).toBe('text of one!')
  await open(1)
  expect(result()?.dataset.result).toBe('text of two!')
})
