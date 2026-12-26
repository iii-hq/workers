// @vitest-environment jsdom
import type { ButtonHTMLAttributes, ReactNode } from 'react'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import type { PreviewState } from './model'
import type { Preview } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const button = ({ acts: _, variant: _v, size: _s, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string }) => <button {...p} />
  const panel = ({ headline, detail }: { headline: ReactNode; detail?: ReactNode }) => <p id="said">{[headline, detail].filter(Boolean).join(' / ')}</p>
  return { Button: button, IconButton: button, Switch: none, DropdownMenuItem: button, BottomSheet: none, BottomSheetContent: none, BottomSheetDescription: none, BottomSheetTitle: none, Checkbox: none, Dialog: none, DialogContent: none, DialogDescription: none, DialogTitle: none, StatusPanel: panel, useConfirm: () => ({ confirm: async () => true, dialog: null }) }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String }))
vi.mock('@iii-dev/native-ui-web/parts', () => ({ Meter: () => null }))
import { PreviewPanel } from './preview'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const preview = {
  preview_id: 'p', action: 'stop', target: {}, will_apply: [{ activity_id: 'wf', name: 'Build the shop site', kind: 'workflow.run' }, { activity_id: 'web', name: 'shop-api', kind: 'browser.session' }],
  stops_with: [{ activity_id: 'step', name: 'build', kind: 'workflow.node', with: 'wf', with_name: 'Build the shop site' }],
  kept_shared: [{ activity_id: 'srv', name: 'Dev server', kind: 'shell.job', used_by: ['t'], used_by_names: ['Integration tests'] }], impacted: [], skipped: [], memory_in_use_bytes: null, requires_approval: false,
} as unknown as Preview

function shown(state: PreviewState) {
  const { button: _, red: _r, failed: _f, ...out } = drawn(state)
  return out
}

/** `red`: how many are listed as ending. `failed`: how many of the list didn't. */
function drawn(state: PreviewState) {
  const box = document.createElement('div')
  const root = createRoot(box)
  const none = () => undefined
  act(() => root.render(<PreviewPanel request={{ action: 'stop', target: { activity_id: 'wf' }, title: 'Build the shop site' }} controls={{ state, includeShared: false, setIncludeShared: none, confirm: none, again: none }} found={{ stop: [], checking: [] }} known={new Map()} projects={[]} onClose={none} onOpenHistory={none} onOpenPolicies={none} onOpenAttention={none} />))
  const numbers = [...box.querySelectorAll('section.is-stop .cp-grp-n b')].map((b) => Number(b.textContent))
  const out = { button: [...box.querySelectorAll('footer button')].at(-1)?.textContent ?? null, red: numbers.reduce((a, b) => a + b, 0), failed: box.querySelectorAll('li.is-failed').length, said: box.querySelector('#said')?.textContent ?? null, rows: [...box.querySelectorAll('li')].map((li) => li.textContent?.replace(/\s+/g, ' ')), groups: [...box.querySelectorAll('section')].map((s) => s.getAttribute('aria-label')) }
  act(() => root.unmount())
  return out
}

it('the preview lists each group, and under a name who it is about (D-98)', () => {
  expect(shown({ phase: 'ready', preview, changed: null })).toEqual({
    said: null,
    groups: ['2 will stop', '1 stops too', '1 kept'],
    rows: ['Build the shop site', 'shop-api', 'buildwith Build the shop site', 'Dev serverused by Integration tests'],
  })
})

it('after a stop, what is still running is there by name, with why (D-97)', () => {
  const done = (status: string, results: object[]) => shown({ phase: 'done', preview, outcome: status === 'completed' ? 'completed' : 'partial', command: { command_id: 'c', status, results } as never })
  expect(done('partial', [{ activity_id: 'web', name: 'shop-api', status: 'refused', reason: 'provider_unavailable' }, { activity_id: 'wf', status: 'completed' }])).toEqual({
    said: "Stopped 2 · 1 didn't stop",
    groups: ['2 still running'],
    rows: ["shop-apiits worker isn't connected", 'Dev serverused by Integration tests'],
  })
  // It said "Nothing else was using it" of a server two others use.
  expect(done('completed', [])).toEqual({ said: 'Stopped 3', groups: ['1 still running'], rows: ['Dev serverused by Integration tests'] })
})

it('the button, the list and the result say the same number: all that stops', () => {
  const command = (status: string, results: object[]) => ({ command_id: 'c', status, results }) as never
  const asked = drawn({ phase: 'ready', preview, changed: null })
  expect([asked.red, asked.button]).toEqual([3, 'Stop 3'])
  expect(drawn({ phase: 'running', preview }).button).toBe('Stopping 3…')
  expect(drawn({ phase: 'done', preview, outcome: 'completed', command: command('completed', []) }).said).toBe('Stopped 3')

  // The workflow didn't stop, so neither did its step: two in the headline, two marked in the list.
  const part = drawn({ phase: 'done', preview, outcome: 'partial', command: command('partial', [{ activity_id: 'wf', status: 'failed', reason: 'call_failed' }, { activity_id: 'web', status: 'completed' }]) })
  expect([part.said, part.failed]).toEqual(["Stopped 1 · 2 didn't stop", 2])
  expect(part.rows.slice(0, 2)).toEqual(["Build the shop siteits worker didn't answer", 'buildwith Build the shop site'])
  const none = drawn({ phase: 'done', preview, outcome: 'failed', command: command('refused', []) })
  expect([none.said, none.failed]).toEqual(["3 didn't stop", 3])

  // An older machine says nothing of what goes along: what it is told to stop is all there is to count.
  const { stops_with: _, ...older } = preview
  const before = drawn({ phase: 'ready', preview: older, changed: null })
  expect([before.red, before.button]).toEqual([2, 'Stop 2'])
  expect(drawn({ phase: 'done', preview: older, outcome: 'completed', command: command('completed', []) }).said).toBe('Stopped 2')
})
