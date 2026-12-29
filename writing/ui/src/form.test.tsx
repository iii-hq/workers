// @vitest-environment jsdom

import type {
  ConfigFormProps,
  ExtensionIii,
  JsonValue,
  ModelPickerProps,
  SettingsFieldProps,
} from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { WritingForm } from './form'

// The console brings these at runtime; plain elements with the same contract stand in.
vi.mock('@iii-dev/console-ui', () => {
  type ButtonProps = ComponentProps<'button'> & { variant?: string; size?: string }
  const Box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    Badge: Box,
    Button: ({ variant: _, size: __, ...props }: ButtonProps) => <button {...props} />,
    CollapsibleCard: ({
      open,
      onOpenChange,
      children,
    }: {
      open: boolean
      onOpenChange(next: boolean): void
      children: ReactNode
    }) => (
      // biome-ignore lint/a11y: only passes the trigger's click on
      <div
        data-open={open}
        onClick={(event) =>
          (event.target as Element).closest('[data-trigger]')?.parentElement === event.currentTarget &&
          onOpenChange(!open)
        }
      >
        {children}
      </div>
    ),
    CollapsibleCardContent: Box,
    CollapsibleCardTrigger: (props: ButtonProps) => <button data-trigger {...props} />,
    IconButton: ({ label, variant: _, size: __, ...props }: ButtonProps & { label: string }) => (
      <button aria-label={label} {...props} />
    ),
    Input: ({ onChange, ...props }: { onChange(next: string): void }) => (
      <input {...props} onChange={(event) => onChange(event.target.value)} />
    ),
    ModelPicker: ({ value, options, automatic, placeholder, onChange }: ModelPickerProps) => (
      <div data-picker={value ?? automatic?.label ?? placeholder}>
        {automatic ? (
          <button type="button" onClick={automatic.onSelect}>
            {automatic.label}
          </button>
        ) : null}
        {options.map((option) => (
          <button type="button" key={option.id} onClick={() => onChange(option.id)}>
            {option.label}
          </button>
        ))}
      </div>
    ),
    Select: ({ value, placeholder }: { value?: string; placeholder?: string }) => <div>{value ?? placeholder}</div>,
    Selector: ({ options, onChange }: { options: { value: string; label: string }[]; onChange(next: string): void }) =>
      options.map((option) => (
        <button type="button" key={option.value} onClick={() => onChange(option.value)}>
          Add {option.label}
        </button>
      )),
    SettingsField: ({ label, field, description, error, renderControl }: SettingsFieldProps) => (
      <div>
        {label} {description} {error}
        {renderControl({ id: String(field), 'data-field': field })}
      </div>
    ),
    SettingsList: Box,
    SettingsRow: ({ label, action }: { label: ReactNode; action: ReactNode }) => (
      <div>
        {label} {action}
      </div>
    ),
    SettingsSection: ({ title, description, children, ...props }: Record<string, ReactNode>) => (
      <section {...(props as object)}>
        <h2>{title}</h2>
        {description}
        {children}
      </section>
    ),
    ShadcnTextarea: (props: ComponentProps<'textarea'>) => <textarea {...props} />,
    Skeleton: () => <div>Loading</div>,
    StatusPanel: ({ headline, detail, action }: Record<string, ReactNode>) => (
      <div role="alert">
        {headline} {detail} {action}
      </div>
    ),
  }
})

const defaults = { instructions: 'Name the subject', template: null, max_chars: 60 }
const ANSWERS: Record<string, unknown> = {
  'writing::kinds': {
    automatic_model: 'openai::gpt-6-luna',
    complete: true,
    refused: [],
    kinds: [
      {
        id: 'commit',
        label: 'Commit message',
        worker: 'ide',
        running: true,
        defaults: { ...defaults, template: 'Why' },
      },
      { id: 'email', label: 'email', worker: null, running: false, defaults: null },
      { id: 'title', label: 'Title', worker: 'writing', running: true, defaults },
    ],
  },
  'router::models::list': { models: [{ id: 'gpt-6-luna', provider: 'openai', display_name: 'GPT-6 Luna' }] },
  'harness::projects::list': { version: 2, projects: [{ id: 'p1', name: 'Atlas' }] },
}

let root: Root | undefined
afterEach(() => {
  act(() => root?.unmount())
  document.body.innerHTML = ''
})

/** The page over `value`; `saved()` is what the host would store. */
async function show(value: JsonValue, answers = ANSWERS, extra: Partial<ConfigFormProps> = {}) {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  const page = document.body.appendChild(document.createElement('div'))
  let current = value
  const iii = {
    browserId: 'tab',
    on: () => () => {},
    observe: () => () => {},
    call: async (id: string) => {
      if (id in answers) return answers[id]
      throw { code: 'function_not_found', message: `${id} not found` }
    },
  } as unknown as ExtensionIii
  const schema = {
    properties: { fallback_models: { default: ['gpt-6-luna', 'big-pickle'] }, thinking: { default: 'low' } },
  }
  function Host() {
    const [draft, setDraft] = useState(value)
    current = draft
    return <WritingForm id="writing" schema={schema} value={draft} onChange={setDraft} iii={iii} {...extra} />
  }
  root = createRoot(page)
  await act(async () => root?.render(<Host />))
  const buttons = () => [...page.querySelectorAll('button')]
  const click = (name: string) =>
    act(async () => {
      const nameOf = (button: HTMLButtonElement) => button.getAttribute('aria-label') ?? button.textContent
      const found =
        buttons().find((button) => nameOf(button) === name) ??
        buttons().find((button) => nameOf(button)?.startsWith(name))
      if (!found) throw new Error(`no button ${name}`)
      found.click()
    })
  const type = (field: string, text: string) =>
    act(async () => {
      const input = page.querySelector<HTMLInputElement>(`[id="${field}"]`)
      if (!input) throw new Error(`no field ${field}`)
      const proto = input.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype
      Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(input, text)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  return { page, click, type, saved: () => current }
}

it('names the automatic model and goes back to it without a trace', async () => {
  const { page, click, saved } = await show({ model: 'openai::gpt-6-luna' })
  expect(page.querySelector('[data-picker]')?.getAttribute('data-picker')).toBe('openai::gpt-6-luna')
  await click('Automatic · GPT-6 Luna')
  expect(saved()).toEqual({})
})

it('opens a kind with what its worker brings, and clears both title instructions at once', async () => {
  const { page, click, type, saved } = await show({ title_instructions: 'In English' })
  expect(page.textContent).not.toContain('Your instructions')
  await click('All titles')
  const field = 'kinds.title.instructions'
  expect(page.querySelector<HTMLTextAreaElement>(`[id="${field}"]`)?.value).toBe('In English')
  await type(field, '')
  expect(saved()).toEqual({})
  expect(page.textContent).toContain('Name the subject')
  await type('kinds.title.max_chars', '40')
  expect(saved()).toEqual({ kinds: { title: { max_chars: 40 } } })
})

it('says that a kind is stopped and keeps its settings', async () => {
  const { page, saved } = await show({ kinds: { email: { max_chars: 900 } } })
  expect(page.textContent).toContain('emailIts worker is stopped')
  expect(saved()).toEqual({ kinds: { email: { max_chars: 900 } } })
})

it('says why the description of a kind does not count', async () => {
  const refused = [{ id: 'email', problem: 'unknown field `max_char`' }]
  const kinds = { ...(ANSWERS['writing::kinds'] as object), refused }
  const { page } = await show({}, { ...ANSWERS, 'writing::kinds': kinds })
  expect(page.textContent).toContain('describes it wrongly: unknown field `max_char`. Your settings are kept.')
})

it('keeps a project open while its only setting is emptied, and saves nothing for it', async () => {
  const { page, click, type, saved } = await show({ style: 'Plain' })
  await click('Add Atlas')
  expect(saved()).toEqual({ style: 'Plain' })
  await type('scopes.project:p1.style', 'Formal')
  expect(saved()).toEqual({ style: 'Plain', scopes: { 'project:p1': { style: 'Formal' } } })
  await type('scopes.project:p1.style', '')
  expect(saved()).toEqual({ style: 'Plain' })
  expect(page.querySelector('[id="scopes.project:p1.style"]')).not.toBeNull()
  await click('Remove what is different in Atlas')
  expect(page.querySelector('[id="scopes.project:p1.style"]')).toBeNull()
  expect(document.activeElement).toBe(page.querySelector('[data-field=scopes]'))
})

it('adds a repository from its address and changes it', async () => {
  const { page, click, type, saved } = await show({})
  const field = page.querySelector<HTMLInputElement>('input[placeholder="owner/name"]')?.id ?? ''
  await type(field, 'app')
  await click('Add')
  expect(page.textContent).toContain('Type its name, such as owner/name.')
  await type(field, 'https://ada:made-up@github.com/ada/app.git')
  await click('Add')
  // Nothing is saved before something is different there.
  expect(saved()).toEqual({})
  await type('scopes.repo:ada/app.style', 'Short')
  expect(saved()).toEqual({ scopes: { 'repo:ada/app': { style: 'Short' } } })
  // Once more: its card opens and takes the focus instead of nothing happening.
  await click('ada/appRepository')
  await type(field, 'ada/app')
  await click('Add')
  expect(document.activeElement?.textContent).toContain('ada/app')
  expect(document.activeElement?.closest('[data-open]')?.getAttribute('data-open')).toBe('true')
  expect(saved()).toEqual({ scopes: { 'repo:ada/app': { style: 'Short' } } })
})

it('changes and removes a place that is no project of the person', async () => {
  const { page, click, type, saved } = await show({
    scopes: { 'repo:o/n': { style: 'Short' }, 'project:p1': { style: 'Formal' }, 'team:blue': { style: 'Loud' } },
  })
  expect(page.textContent).toContain('team:blueAnother place')
  await click('o/nRepository')
  await type('scopes.repo:o/n.style', 'Shorter')
  expect(saved()).toMatchObject({ scopes: { 'repo:o/n': { style: 'Shorter' } } })
  await click('Remove what is different in o/n')
  expect(saved()).toEqual({ scopes: { 'project:p1': { style: 'Formal' }, 'team:blue': { style: 'Loud' } } })
})

it('has no projects part without a harness, and takes no project for another place', async () => {
  const { 'harness::projects::list': _, ...answers } = ANSWERS
  const scopes = { 'repo:o/n': { style: 'Short' }, 'project:p1': { style: 'Formal' } }
  const { page, saved } = await show({ scopes }, answers)
  expect(page.textContent).not.toContain('Different in a project')
  expect(page.textContent).toContain('o/nRepository')
  expect(page.textContent).not.toContain('project:p1')
  expect(page.querySelector('[role=alert]')).toBeNull()
  expect(saved()).toEqual({ scopes })
})

it('changes the order, and goes back to the standard one', async () => {
  const { click, saved } = await show({})
  await click('Advanced')
  await click('Move big-pickle, from any provider up')
  expect(saved()).toEqual({ fallback_models: ['big-pickle', 'gpt-6-luna'] })
  await click('Move big-pickle, from any provider down')
  expect(saved()).toEqual({})
  await click('Move big-pickle, from any provider up')
  await click('Remove big-pickle')
  expect(saved()).toEqual({ fallback_models: ['gpt-6-luna'] })
  await act(async () => new Promise<void>((done) => requestAnimationFrame(() => done())))
  expect(document.activeElement?.getAttribute('aria-label')).toMatch(/^Remove gpt-6-luna/)
  await click('Back to the standard order')
  expect(saved()).toEqual({})
})

it('opens the field a link asks for', async () => {
  const { page } = await show({}, ANSWERS, { focusField: ['title_instructions'] })
  expect(document.activeElement?.textContent).toContain('All titles')
  expect(page.querySelector('[id="kinds.title.instructions"]')).not.toBeNull()
})

it('says what is missing when the worker does not answer', async () => {
  const { page } = await show({ style: 'Plain' }, {})
  expect(page.querySelector('[role=alert]')?.textContent).toContain('Your settings are kept.')
  expect(page.querySelector<HTMLTextAreaElement>('[id="style"]')?.value).toBe('Plain')
})
