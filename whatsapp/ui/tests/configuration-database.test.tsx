// @vitest-environment jsdom
import type { ConfigFormProps, Host, RawValueInputProps, SettingsFieldProps, StatusPanelProps } from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { WhatsAppConfigForm } from '../src/configuration'
import { CLOUD_DEFAULTS, DEFAULTS, type ConfigStatus } from '../src/model'

vi.mock('@iii-dev/console-ui', () => ({
  Badge: ({ children, variant: _variant }: { children: ReactNode; variant?: string }) => <span data-badge>{children}</span>,
  Button: ({ children, variant: _variant, ...props }: ComponentProps<'button'> & { variant?: string }) => <button {...props}>{children}</button>,
  Input: ({ onChange, ...props }: Omit<ComponentProps<'input'>, 'onChange'> & { onChange(value: string): void }) => <input {...props} onChange={(event) => onChange(event.target.value)} />,
  Switch: ({ checked, ...props }: ComponentProps<'input'>) => <input {...props} type='checkbox' checked={checked} />,
  RawValueInput: ({ onChange, onUseLiteral, replacementLabel, kind, label, ...props }: RawValueInputProps) => <div data-raw-kind={kind}><input {...props} onChange={(event) => onChange(event.target.value)} /><button onClick={onUseLiteral}>Use {replacementLabel} for {label}</button></div>,
  SettingsList: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  SettingsSection: ({ title, description, children }: { title: string; description?: ReactNode; children: ReactNode }) => <section><h3>{title}</h3>{description && <p>{description}</p>}{children}</section>,
  SettingsField: ({ field, label, description, error, renderControl }: SettingsFieldProps) => {
    const id = `configuration-${field}`
    return <div data-settings-field={field}><label htmlFor={id}>{label}</label>{description && <p>{description}</p>}{error && <p role='alert'>{error}</p>}{renderControl({ id, name: field, 'data-field': field, 'aria-invalid': error ? true : undefined })}</div>
  },
  StatusPanel: ({ headline, detail, action, variant: _variant, ...props }: StatusPanelProps) => <section {...props}><strong>{headline}</strong><span>{detail}</span>{action}</section>,
}))

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const applied: ConfigStatus = { id: 'database-test', source: 'central', last_outcome: 'applied', last_error: null, rejected_reloads: 0, restart_required_fields: [], active: { ...DEFAULTS } }
const schema = { type: 'object', properties: { ...Object.fromEntries(Object.keys(DEFAULTS).map((key) => [key, {}])), cloud: { type: 'object' }, database: { type: 'object' } } }
const connection = (name: string, driver = 'sqlite', problem: string | null = null) => ({ name, driver, usable: problem === null, problem })
const cleanups: Array<() => void> = []

async function render(database: unknown, reply: unknown) {
  let next = reply
  const call = vi.fn(async (functionId: string) => {
    if (functionId === 'whatsapp::config-status') return applied
    if (functionId === 'whatsapp::database-connections') {
      if (next instanceof Error) throw next
      return next
    }
    throw new Error(`unexpected call: ${functionId}`)
  })
  const host = { iii: { call, on: () => () => {}, observe: () => () => {}, browserId: 'test' } } as unknown as Host
  const container = document.createElement('div'); document.body.append(container)
  const root = createRoot(container)
  const value = { ...DEFAULTS, cloud: { ...CLOUD_DEFAULTS }, ...(database === undefined ? {} : { database }) } as ConfigFormProps['value']
  await act(async () => root.render(<WhatsAppConfigForm host={host} id='database-test' schema={schema} value={value} onChange={vi.fn()} />))
  await act(async () => { await Promise.resolve() })
  cleanups.push(() => { act(() => root.unmount()); container.remove() })
  const section = () => Array.from(container.querySelectorAll('h3')).find((item) => item.textContent === 'Database worker')!.closest('section')!
  return {
    call, section,
    text: () => section().textContent ?? '',
    row: (name: string) => section().querySelector<HTMLElement>(`[data-connection='${name}']`),
    reply(value: unknown) { next = value },
    async click(label: string) {
      const button = Array.from(section().querySelectorAll('button')).find((item) => item.textContent === label)
      expect(button, `Missing button: ${label}`).toBeDefined()
      await act(async () => { button!.click() })
      await act(async () => { await Promise.resolve() })
    },
  }
}

afterEach(() => {
  for (const cleanup of cleanups.splice(0)) cleanup()
  vi.restoreAllMocks()
})

function expectNoConnectionWarning(text: string) {
  expect(text).not.toContain('Connection not found')
  expect(text).not.toContain('Connection cannot be used')
}

function unmountAll() {
  for (const cleanup of cleanups.splice(0)) cleanup()
}

describe('database connections', () => {
  it('database connections: type labels', async () => {
    const view = await render({ name: 'whatsapp' }, { namespace: '', connections: [
      connection('whatsapp'), connection('pg', 'postgres'), connection('my', 'mysql'), connection('ora', 'oracle', 'unsupported_driver'),
    ] })
    expect(view.call).toHaveBeenCalledWith('whatsapp::database-connections')
    expect(view.text()).toContain('Connections in the database worker')
    expect(view.row('whatsapp')?.textContent).toContain('SQLite')
    expect(view.row('pg')?.textContent).toContain('PostgreSQL')
    expect(view.row('my')?.textContent).toContain('MySQL')
    expect(view.row('ora')?.textContent).toContain('oracle')
    expect(view.row('ora')?.textContent).toContain('Cannot be used')
  })

  it('database connections: usable name', async () => {
    const view = await render({ name: 'pg' }, { namespace: '', connections: [connection('whatsapp'), connection('pg', 'postgres')] })
    expectNoConnectionWarning(view.text())
    expect(view.row('pg')?.textContent).toContain('Selected')
    expect(view.row('whatsapp')?.textContent).not.toContain('Selected')
  })

  it('database connections: empty name', async () => {
    for (const database of [undefined, {}, { name: '' }]) {
      const view = await render(database, { namespace: '', connections: [connection('whatsapp'), connection('shared', 'sqlite', 'sqlite_pool')] })
      expect(view.row('whatsapp')?.textContent).toContain('Selected')
      expect(view.row('shared')?.textContent).not.toContain('Selected')
      expectNoConnectionWarning(view.text())
      unmountAll()
    }
  })

  it('database connections: sqlite pool', async () => {
    const view = await render({ name: 'shared' }, { namespace: '', connections: [connection('whatsapp'), connection('shared', 'sqlite', 'sqlite_pool')] })
    expect(view.text()).toContain('Connection cannot be used')
    expect(view.text()).toContain('SQLite connections need a dedicated pool with max 1.')
    expect(view.row('shared')?.textContent).toContain('Cannot be used')
  })

  it('database connections: unsupported driver', async () => {
    const view = await render({ name: 'ora' }, { namespace: '', connections: [connection('ora', 'oracle', 'unsupported_driver')] })
    expect(view.text()).toContain('Connection cannot be used')
    expect(view.text()).toContain('WhatsApp can use SQLite, PostgreSQL or MySQL connections only.')
  })

  it('database connections: unavailable connection', async () => {
    const view = await render({ name: 'pg' }, { namespace: '', connections: [connection('pg', 'postgres', 'unavailable')] })
    expect(view.text()).toContain('Connection cannot be used')
    expect(view.text()).toContain('The database worker reports this connection as unavailable. Check it in the database worker, then restart WhatsApp.')
  })

  it('database connections: exact match', async () => {
    for (const name of ['WhatsApp', ' whatsapp', 'missing-db']) {
      const view = await render({ name }, { namespace: '', connections: [connection('whatsapp')] })
      expect(view.text()).toContain('Connection not found')
      expect(view.text()).toContain(`The database worker has no connection named "${name}". Add it there or enter one of the names below.`)
      expect(view.row('whatsapp')?.textContent).not.toContain('Selected')
      unmountAll()
    }
  })

  it('database connections: empty list', async () => {
    const view = await render({ name: 'whatsapp' }, { namespace: '', connections: [] })
    expect(view.text()).toContain('Connection not found')
    expect(view.text()).toContain('The database worker has no connection named "whatsapp". Add it there.')
    expect(view.text()).not.toContain('names below')
  })

  it('database connections: template name', async () => {
    for (const name of ['${WHATSAPP_DB}', 'prod-${ENV}']) {
      const view = await render({ name }, { namespace: '', connections: [connection('whatsapp'), connection('shared', 'sqlite', 'sqlite_pool')] })
      expect(view.row('whatsapp')).not.toBeNull()
      expect(view.row('shared')).not.toBeNull()
      expectNoConnectionWarning(view.text())
      expect(view.text()).not.toContain('Selected')
      unmountAll()
    }
  })

  it('database connections: unavailable', async () => {
    const view = await render({ name: 'missing-db' }, new Error('database worker down'))
    expect(view.text()).toContain('Database connections unavailable')
    expect(view.text()).toContain('The list could not be read from the database worker.')
    expectNoConnectionWarning(view.text())
    expect(view.section().querySelector('[data-field="database.name"]')).not.toBeNull()
    const calls = () => view.call.mock.calls.filter(([functionId]) => functionId === 'whatsapp::database-connections').length
    const before = calls()
    view.reply({ namespace: '', connections: [connection('whatsapp')] })
    await view.click('Try again')
    expect(calls()).toBe(before + 1)
    expect(view.text()).not.toContain('Database connections unavailable')
    expect(view.text()).toContain('Connection not found')
  })

  it('database connections: refresh adds a connection', async () => {
    const view = await render({ name: 'pg' }, { namespace: '', connections: [connection('whatsapp')] })
    expect(view.text()).toContain('Connection not found')
    expect(view.row('pg')).toBeNull()
    const calls = () => view.call.mock.calls.filter(([functionId]) => functionId === 'whatsapp::database-connections').length
    const before = calls()
    view.reply({ namespace: '', connections: [connection('whatsapp'), connection('pg', 'postgres')] })
    await view.click('Refresh')
    expect(calls()).toBe(before + 1)
    expect(view.row('pg')?.textContent).toContain('PostgreSQL')
    expect(view.row('pg')?.textContent).toContain('Selected')
    expect(view.text()).not.toContain('Connection not found')
  })

  it('database connections: refresh fails', async () => {
    const view = await render({ name: 'whatsapp' }, { namespace: '', connections: [connection('whatsapp')] })
    expect(view.row('whatsapp')).not.toBeNull()
    view.reply(new Error('database worker down'))
    await view.click('Refresh')
    expect(view.text()).toContain('Database connections unavailable')
    const retry = Array.from(view.section().querySelectorAll('button')).find((item) => item.textContent === 'Try again')
    expect(retry).toBeDefined()
    expect(view.row('whatsapp')).toBeNull()
  })

  it('database connections: malformed', async () => {
    for (const reply of [{ namespace: '' }, { namespace: '', connections: null }, null, 'connections']) {
      const view = await render({ name: 'missing-db' }, reply)
      expect(view.text()).toContain('Database connections unavailable')
      expect(view.text()).toContain('The list could not be read from the database worker.')
      expectNoConnectionWarning(view.text())
      unmountAll()
    }
  })

  it('database connections: other namespace', async () => {
    const notice = 'Showing connections from the active namespace. Restart the worker to check the new namespace.'
    const cases: Array<[unknown, string]> = [[{ name: 'missing-db', namespace: 'next' }, ''], [{ name: 'missing-db' }, 'active'], [{ name: 'shared', namespace: '${NS}' }, '']]
    for (const [database, namespace] of cases) {
      const view = await render(database, { namespace, connections: [connection('whatsapp'), connection('shared', 'sqlite', 'sqlite_pool')] })
      expect(view.text()).toContain(notice)
      expectNoConnectionWarning(view.text())
      expect(view.row('whatsapp')).not.toBeNull()
      unmountAll()
    }
    const same = await render({ name: 'whatsapp', namespace: 'active' }, { namespace: 'active', connections: [connection('whatsapp')] })
    expect(same.text()).not.toContain(notice)
    expect(same.row('whatsapp')?.textContent).toContain('Selected')
  })
})
