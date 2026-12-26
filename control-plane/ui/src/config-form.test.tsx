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
  return { Eyebrow: box, Input: input, SegmentedControl: choice, Selector: choice }
})
vi.mock('@iii-dev/console-ui/format', () => ({
  errorCode: () => 'failed',
  errorMessage: String,
  formatBytes: String,
  formatRelative: String,
  formatDuration: String,
}))

import { PoliciesForm } from './config-form'
import { DAILY } from './rules'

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
  iii: {
    call: async (id: string) =>
      id === 'control-plane::providers::list'
        ? { providers }
        : {
            projects: [
              { id: 'pa', name: 'Loja' },
              { id: 'pb', name: 'Site' },
            ],
          },
  },
} as unknown as Host
const rule = (when: string, does: string, kinds = ['agent.session']) => ({ when, do: does, kinds })

const form = (
  value: Partial<PolicyConfig>,
  onChange: (next: never) => void = () => undefined,
  focusField?: string[],
) => (
  <PoliciesForm
    host={host}
    id="control-plane"
    schema={null}
    value={value as never}
    onChange={onChange}
    focusField={focusField}
  />
)
const draw = (...props: Parameters<typeof form>) => act(async () => root.render(form(...props)))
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

const field = (label: string) =>
  [...box.querySelectorAll('label')].find((l) => l.querySelector('.cp-ui-weight')?.textContent === label)
const type = (label: string, text: string) =>
  act(() => {
    const input = field(label)?.querySelector('input') as HTMLInputElement
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })

it('limits the cost per day of the machine and of a project, and keeps the other limits (D-334)', async () => {
  let saved = {
    budgets: {
      machine: { reserve_memory_bytes: 1024 ** 3 },
      projects: { loja: { daily_cost_usd: 5, max_concurrent_agents: 2 } },
      kinds: {},
    },
  } as unknown as PolicyConfig
  const change = (next: never) => {
    saved = next
    root.render(form(saved, change))
  }
  await draw(saved, change)
  expect(field('Cost per day')?.textContent).toContain('New agents ask you first. The ones that run go on.')
  type('Cost per day', '20')
  type('Loja · cost per day', '')
  expect(field('Loja · cost per day'), 'the field stays while it is empty').toBeTruthy()
  type('Loja · cost per day', '7')
  const add = box.querySelector('[aria-label="Limit the cost per day of a project"]')
  expect([...(add?.querySelectorAll('button') ?? [])].map((b) => b.textContent)).toEqual(['Site'])
  act(() => add?.querySelector('button')?.click())
  type('Site · cost per day', '3')
  expect(saved.budgets).toMatchObject({
    machine: { reserve_memory_bytes: 1024 ** 3, daily_cost_usd: 20 },
    projects: { loja: { daily_cost_usd: 7, max_concurrent_agents: 2 }, pb: { daily_cost_usd: 3 } },
  })
})

it('a link to the limit lands on its field, once (D-334)', async () => {
  Element.prototype.scrollIntoView = () => undefined
  await draw({}, undefined, [...DAILY])
  expect(document.activeElement).toBe(field('Cost per day')?.querySelector('input'))
  ;(field('Longest run')?.querySelector('input') as HTMLInputElement).focus()
  await draw({}, undefined, [...DAILY])
  expect(document.activeElement, 'typing elsewhere keeps the place').toBe(field('Longest run')?.querySelector('input'))
})
