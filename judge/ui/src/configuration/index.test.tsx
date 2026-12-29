// @vitest-environment jsdom

import type { ConfigFormProps, ExtensionIii, SettingsFieldProps } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { JudgeRoutingForm, listProviders } from './index'

// The console provides these components via its import map. Mirror the public
// contract so the form can run without a live console or configuration store.
vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ children, ...props }: ButtonHTMLAttributes<HTMLButtonElement>) => <button {...props}>{children}</button>,
  Chip: ({ tone, children }: { tone?: string; children: ReactNode }) => <span data-chip={tone}>{children}</span>,
  SettingsField: ({ id, field, label, description, error, meta, renderControl }: SettingsFieldProps) => (
    <div data-field={field}>
      <label htmlFor={id}>{label}</label>
      <span id={`${id}-description`}>{description}</span>
      {meta ? <div data-meta>{meta}</div> : null}
      {error ? <span id={`${id}-error`}>{error}</span> : null}
      {renderControl({ id: id!, name: field, 'aria-describedby': `${id}-description` })}
    </div>
  ),
  SettingsList: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  uiClasses: { spin: 'spin' },
  SettingsSection: ({ title, description, action, children }: { title: string; description: string; action?: ReactNode; children: ReactNode }) => (
    <section>
      <h2>{title}</h2>
      <p>{description}</p>
      {action}
      {children}
    </section>
  ),
  Switch: ({ onChange, ...props }: InputHTMLAttributes<HTMLInputElement>) => (
    <input type="checkbox" {...props} onChange={onChange} />
  ),
  StatusPanel: ({ variant, headline, detail, action }: { variant?: string; headline: ReactNode; detail?: ReactNode; action?: ReactNode }) => (
    <div role="alert" data-variant={variant}>
      {headline}
      {detail}
      {action}
    </div>
  ),
}))

const registry = {
  functions: [
    { function_id: 'judge-typesafe::evaluate', namespace: 'my-project', worker_name: 'judge-typesafe' },
    { function_id: 'judge-typesafe::cancel', namespace: 'my-project', worker_name: 'judge-typesafe' },
    { function_id: 'judge-typesafe::status', namespace: 'my-project', worker_name: 'judge-typesafe' },
    { function_id: 'judge-local-llm::evaluate', namespace: 'my-project', worker_name: 'judge-local-llm' },
    { function_id: 'judge-laya::configuration-id', namespace: 'my-project', worker_name: 'judge-laya' },
    { function_id: 'judge::evaluate', namespace: 'my-project', worker_name: 'judge' },
    { function_id: 'judgemental::evaluate', namespace: 'my-project', worker_name: 'judgemental' },
  ],
}
type Engine = Pick<ExtensionIii, 'call'>
const engine = (reply: unknown = registry) => {
  const call = vi.fn(async (_id: string, _payload?: Record<string, unknown>, _options?: { timeoutMs?: number }) => {
    if (reply instanceof Error) throw reply
    return reply
  })
  return { call } as unknown as Engine & { call: typeof call }
}

let root: Root | undefined
async function mount(
  value: ConfigFormProps['value'],
  iii = engine(),
  extra: Partial<ConfigFormProps> = {},
) {
  const container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
  const onChange = vi.fn()
  await act(async () =>
    root!.render(<JudgeRoutingForm id="judge" schema={{}} value={value} onChange={onChange} iii={iii} {...extra} />),
  )
  return { container, onChange, iii }
}
/** The judge rows of the Default judge group, by provider id. */
const rows = (container: HTMLElement) =>
  [...container.querySelectorAll<HTMLButtonElement>('[data-judge-choice]')].map((row) => row.dataset.judgeChoice)
const row = (container: HTMLElement, provider: string) =>
  container.querySelector<HTMLButtonElement>(`[data-judge-choice="${provider}"]`)!
const description = (container: HTMLElement, provider: string) =>
  row(container, provider).querySelector('.judge-ui-form-judge-description')?.textContent

afterEach(async () => {
  if (root) await act(async () => root!.unmount())
  root = undefined
  document.body.innerHTML = ''
})

describe('listProviders', () => {
  it('keeps one row per judge-<provider> worker answering evaluate, noting which answer status', async () => {
    await expect(listProviders(engine())).resolves.toEqual([
      { provider: 'laya', worker: 'judge-laya', namespace: 'my-project', status: false },
      { provider: 'local-llm', worker: 'judge-local-llm', namespace: 'my-project', status: false },
      { provider: 'typesafe', worker: 'judge-typesafe', namespace: 'my-project', status: true },
    ])
  })
})

describe('JudgeRoutingForm', () => {
  it('offers the registered providers as rows with their names, and marks the selection as registered', async () => {
    const { container, iii } = await mount({ provider: 'typesafe' })
    expect(iii.call).toHaveBeenCalledWith('engine::functions::list', { prefix: 'judge-', include_internal: true }, { timeoutMs: 10_000 })
    expect(rows(container)).toEqual(['laya', 'local-llm', 'typesafe'])
    expect(row(container, 'typesafe').textContent).toContain('Jev')
    expect(description(container, 'typesafe')).toBe('judge-typesafe · my-project')
    expect(description(container, 'laya')).toBe('judge-laya · my-project')
    expect(row(container, 'typesafe').getAttribute('aria-pressed')).toBe('true')
    expect(row(container, 'laya').getAttribute('aria-pressed')).toBe('false')
    expect(container.querySelector('[role="alert"]')).toBeNull()
  })

  it('emits the chosen provider and preserves unknown fields', async () => {
    const value = Object.freeze({ provider: 'typesafe', future: { keep: true } })
    const { container, onChange } = await mount(value)
    await act(async () => row(container, 'local-llm').click())
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ ...value, provider: 'local-llm' })
  })

  it('leaves an empty entry empty when the built-in default is picked again', async () => {
    const { container, onChange } = await mount({ future: { keep: true } })
    expect(row(container, 'typesafe').getAttribute('aria-pressed')).toBe('true')
    expect(description(container, 'typesafe')).toBe('Built-in default · judge-typesafe · my-project')
    await act(async () => row(container, 'typesafe').click())
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ future: { keep: true } })
  })

  it('keeps an unregistered stored provider selectable and warns that calls will fail', async () => {
    const { container } = await mount({ provider: 'missing' })
    expect(row(container, 'missing').getAttribute('aria-pressed')).toBe('true')
    expect(description(container, 'missing')).toBe('missing is not running')
    const alert = container.querySelector('[role="alert"][data-variant="warn"]')
    expect(alert?.textContent).toContain('missing is not running')
    expect(alert?.textContent).toContain('Calls fail until it starts')
  })

  it('treats an empty entry as the built-in default and reports it against the registry', async () => {
    const { container } = await mount({}, engine({ functions: [] }))
    expect(container.querySelector('[role="alert"]')?.textContent).toContain('Jev is not running')
  })

  it('surfaces a listing failure with a retry that asks the engine again', async () => {
    const iii = engine(new Error('engine offline'))
    const { container } = await mount({ provider: 'typesafe' }, iii)
    const alert = container.querySelector('[role="alert"][data-variant="warn"]')!
    expect(alert.textContent).toContain('engine offline')
    expect(row(container, 'typesafe').getAttribute('aria-pressed')).toBe('true')
    await act(async () => alert.querySelector('button')!.click())
    expect(iii.call).toHaveBeenCalledTimes(2)
  })

  it('shows validation errors on the field and the rest in a panel', async () => {
    const { container } = await mount(
      {},
      engine(),
      { errors: new Map([['/provider', 'must match the pattern'], ['', 'top-level failure']]) },
    )
    expect(container.querySelector('#judge-cfg-provider-error')?.textContent).toBe('must match the pattern')
    expect(container.querySelector('[role="alert"][data-variant="alert"]')?.textContent).toContain('top-level failure')
  })

  it('keeps a non-object value untouched behind an explanation', async () => {
    const { container, onChange, iii } = await mount('${JUDGE_CONFIGURATION}')
    expect(container.textContent).toContain('single value')
    expect(onChange).not.toHaveBeenCalled()
    // Reads only: the judges running, and whether a hosted one holds a key.
    for (const [id] of iii.call.mock.calls) {
      expect(String(id)).toMatch(/^(engine::functions::list|judge-[a-z0-9-]+::status)$/)
    }
  })

  it('shows a provider known only by its configuration id as registered and toggles preload_all', async () => {
    const value = Object.freeze({ provider: 'laya', future: { keep: true } })
    const { container, onChange } = await mount(value)
    expect(row(container, 'laya').getAttribute('aria-pressed')).toBe('true')
    expect(container.querySelector('[role="alert"]')).toBeNull()
    const preload = container.querySelector<HTMLInputElement>('#judge-cfg-preload_all')!
    expect(preload.checked).toBe(false)
    await act(async () => preload.click())
    expect(onChange).toHaveBeenLastCalledWith({ ...value, preload_all: true })
  })

  it('focuses the provider control on a deep link', async () => {
    const { container } = await mount({}, engine(), { focusField: ['provider'] })
    expect(document.activeElement).toBe(container.querySelector('#judge-cfg-provider'))
  })
})
