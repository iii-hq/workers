// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { PolicyConfig } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const input = ({ onChange, ...p }: { onChange: (text: string) => void; value: string }) => (
    <input {...p} onChange={(e) => onChange(e.target.value)} />
  )
  const choice = ({
    options,
    value,
    onChange,
    'aria-label': label,
  }: {
    options: { value: string; label: string }[]
    value: string
    onChange: (v: string) => void
    'aria-label': string
  }) => (
    <fieldset aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" aria-pressed={o.value === value} onClick={() => onChange(o.value)}>
          {o.label}
        </button>
      ))}
    </fieldset>
  )
  return { Eyebrow: box, Input: input, SegmentedControl: choice }
})
vi.mock('@iii-dev/console-ui/format', () => ({
  errorCode: () => 'failed',
  errorMessage: String,
  formatBytes: String,
  formatRelative: String,
  formatDuration: String,
}))

import { PoliciesForm } from './config-form'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let box: HTMLElement
beforeEach(() => {
  box = document.body.appendChild(document.createElement('div'))
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  box.remove()
})

const providers = [
  { kinds: [{ kind: 'agent.session', capabilities: ['stop', 'message'] }] },
  { kinds: [{ kind: 'workflow.run', capabilities: ['stop', 'pause'] }] },
]
const host = {
  iii: { call: async (id: string) => (id === 'control-plane::providers::list' ? { providers } : { projects: [] }) },
} as unknown as Host
const rule = (when: string, does: string, kinds = ['agent.session']) => ({ when, do: does, kinds })

async function draw(value: Partial<PolicyConfig>, onChange: (next: never) => void = () => undefined) {
  await act(async () =>
    root.render(
      <PoliciesForm host={host} id="control-plane" schema={null} value={value as never} onChange={onChange} />,
    ),
  )
}
const choices = (when: string) => {
  const group = box.querySelector(`[aria-label="What to do when ${when}"]`)
  return {
    offered: [...(group?.querySelectorAll('button') ?? [])].map((b) => b.textContent),
    said: group?.nextElementSibling?.textContent,
  }
}

it('offers only what can run, and says what each choice does (D-333)', async () => {
  await draw({
    policies: [
      rule('budget_exceeded', 'notify'),
      rule('max_duration', 'pause', ['workflow.run']),
      rule('failed', 'ask', ['workflow.run']),
      rule('pressure', 'pause', []),
    ],
  })
  expect(choices('Passes its budget')).toEqual({
    offered: ['Tell me', 'Ask me', 'Stop it'],
    said: 'You get a notice, and it goes on spending.',
  })
  expect(choices('Runs too long')).toEqual({
    offered: ['Tell me', 'Ask me', 'Pause it', 'Stop it'],
    said: 'It pauses until you resume it, unless other work uses it.',
  })
  expect(choices('Fails')).toEqual({
    offered: ['Tell me', 'Ask me'],
    said: "You're asked what to do, and nothing else changes until you answer.",
  })
  expect(choices('Machine under pressure')).toEqual({
    offered: ['Tell me', 'Ask me', 'Pause it'],
    said: 'Work in the background pauses until you resume it.',
  })
})

it('keeps the choice that is saved in sight, and says that it cannot run (D-333)', async () => {
  await draw({ policies: [rule('budget_exceeded', 'pause')] })
  expect(choices('Passes its budget')).toEqual({
    offered: ['Tell me', 'Ask me', "Pause it · can't run", 'Stop it'],
    said: "It can't run: iii can't pause agent sessions here, so nothing happens. Choose another.",
  })
})
