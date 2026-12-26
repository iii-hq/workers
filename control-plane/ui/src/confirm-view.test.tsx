// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ActivitySummary, PreviewRequest } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const button = (p: ButtonHTMLAttributes<HTMLButtonElement>) => <button {...p} />
  return { Button: button, IconButton: button, Switch: none, DropdownMenuItem: button, BottomSheet: none, BottomSheetContent: none, BottomSheetDescription: none, BottomSheetTitle: none, Checkbox: none, Dialog: none, DialogContent: none, DialogDescription: none, DialogTitle: none, StatusPanel: none, useConfirm: () => ({ confirm: async () => true, dialog: null }) }
})
vi.mock('@iii-dev/console-ui/format', () => ({ errorCode: () => 'failed', errorMessage: String }))
vi.mock('@iii-dev/native-ui-web/parts', () => ({ Meter: () => null }))
import { type Question, useQuestion } from './confirm-view'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const row = (id: string, name: string, kind: string) =>
  ({ id, name, kind, label: name, parent_id: null, project_id: null, ports: null, used_by_count: 0, observed_state: 'running', capabilities: ['stop', 'resume'], managed_by: 'iii' }) as unknown as ActivitySummary
const schedule = row('sched', 'Diga apenas a palavra pronto', 'schedule.task')
const heavy = row('proc', 'sha256sum', 'shell.job')
const active = [schedule, heavy]
const stopOf = (a: ActivitySummary, from: PreviewRequest['from']): PreviewRequest => ({ action: 'stop', target: { activity_id: a.id }, title: a.name ?? '', from })

let root: Root
let box: HTMLElement
let question: Question
let executed: { id: string; answer: (status: string, results?: object[]) => Promise<void> }[]
let previews: { action: string; shared: boolean }[]

const host = {
  iii: {
    call: async (fn: string, p: { action: string; target: { activity_id: string }; include_shared: boolean; preview_id: string }) => {
      if (fn === 'control-plane::commands::preview') {
        previews.push({ action: p.action, shared: p.include_shared })
        const id = p.target.activity_id
        return { preview_id: `${p.action}:${id}:${previews.length}`, action: p.action, will_apply: [{ activity_id: id, name: active.find((a) => a.id === id)?.name }], kept_shared: [], impacted: [], skipped: [] }
      }
      if (fn === 'control-plane::commands::execute')
        return new Promise((resolve) => executed.push({ id: p.preview_id, answer: (status, results = []) => act(async () => resolve({ command_id: `c-${p.preview_id}`, status, results })) }))
      return {}
    },
  },
} as unknown as Host

const settled = vi.fn()
function Page() {
  question = useQuestion({ host, active, unused: new Set(), phone: false, onSettled: settled, onOpenHistory: settled, onOpenPolicies: settled, onOpenAttention: settled })
  return (
    <>
      <div id="line">{question.line}</div>
      <div id="done">{question.done}</div>
      <div id="strip">{question.stopped?.headline}</div>
    </>
  )
}
const says = (id: string) => box.querySelector(`#${id}`)?.textContent ?? ''
const ask = (r: PreviewRequest) => act(async () => question.ask(r))
const confirm = () => act(async () => question.controls.confirm())

beforeEach(() => {
  executed = []
  previews = []
  settled.mockClear()
  box = document.createElement('div')
  root = createRoot(box)
  act(() => root.render(<Page />))
})
afterEach(() => act(() => root.unmount()))

describe('a result belongs to the command that gave it', () => {
  it('resumes a schedule, then its Stop asks: "Stopped" waits for the answer of the stop', async () => {
    await ask({ ...stopOf(schedule, 'detail'), action: 'resume' })
    await confirm()
    await executed[0]?.answer('completed')
    expect([says('line'), says('done')]).toEqual(['', ''])

    await ask(stopOf(schedule, 'detail'))
    expect(says('line')).toContain('Stop Diga apenas a palavra pronto?')
    expect(says('done')).toBe('')
    expect(executed.map((e) => e.id)).toEqual(['resume:sched:1'])

    await confirm()
    expect(says('done')).toBe('')
    await executed[1]?.answer('completed')
    expect(says('done')).toContain('Stopped Diga apenas a palavra pronto')
  })

  it('tells the page which command was answered, and whether it did it (D-185)', async () => {
    const run = { ...stopOf(schedule, 'row'), action: 'run' }
    await ask(run)
    await confirm()
    expect(settled).not.toHaveBeenCalled()
    await executed[0]?.answer('completed')
    expect(settled.mock.calls).toEqual([[run, true]])
    await ask({ ...run })
    await confirm()
    await executed[1]?.answer('refused')
    expect(settled.mock.calls[1]).toEqual([run, false])
  })

  it("removes a chat's schedule by the name of its row, never by its expression", async () => {
    await ask({ ...stopOf({ ...schedule, name: 'Build orchestrator' }, 'row'), as: 'remove' })
    expect(says('line')).toContain('Remove Build orchestrator?')
    await confirm()
    await executed[0]?.answer('completed')
    expect(says('done')).toContain('Removed Build orchestrator')
  })

  it('minutes after a schedule was removed, the Stop of a heavy process asks about the process', async () => {
    await ask(stopOf(schedule, 'detail'))
    await confirm()
    await executed[0]?.answer('completed')
    expect(says('done')).toContain('Stopped')

    await ask(stopOf(heavy, 'strip'))
    expect(says('line')).toContain('Stop sha256sum?')
    expect([says('done'), says('strip')]).toEqual(['', ''])
    expect(executed).toHaveLength(1)
  })

  it('an answer that comes after another question is not the answer of that question', async () => {
    await ask({ ...stopOf(schedule, 'row'), action: 'resume' })
    await confirm()
    await ask(stopOf(heavy, 'strip'))
    await executed[0]?.answer('completed')
    expect(says('line')).toContain('Stop sha256sum?')
    expect([says('done'), says('strip')]).toEqual(['', ''])
  })

  it('says by name what did not stop, and why in words (D-97)', async () => {
    await ask(stopOf(heavy, 'row'))
    await confirm()
    await executed[0]?.answer('failed', [{ activity_id: 'proc', status: 'refused', reason: 'provider_unavailable', message: 'The provider of this activity is not connected.' }])
    expect(says('line')).toContain("sha256sum didn't stop")
    expect(says('line')).toContain("Its worker isn't connected.")
  })

  it('"Include shared work" is ticked for one question only', async () => {
    await ask(stopOf(schedule, 'detail'))
    await act(async () => question.controls.setIncludeShared(true))
    await ask(stopOf(heavy, 'strip'))
    expect(question.controls.includeShared).toBe(false)
    expect(previews.slice(-1)).toEqual([{ action: 'stop', shared: false }])
  })
})
