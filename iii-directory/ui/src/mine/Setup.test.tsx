// @vitest-environment jsdom
import type { CheckboxProps, ConfirmDialogProps, Host, InputProps } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { setupFixture } from '../../tests/mine.fixture'
import { MineView } from './MineView'
import { suggestPassword } from './password'
import { changed, type SetupRow } from './setup'

vi.mock('@iii-dev/console-ui', () => ({
  Button: 'button',
  Skeleton: 'span',
  List: 'div',
  ListItem: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  Eyebrow: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  EmptyState: () => null,
  StatusPanel: ({ headline }: { headline: string }) => <div>{headline}</div>,
  Checkbox: ({ label, indeterminate: _, ...props }: CheckboxProps) => (
    <label>
      <input type="checkbox" {...props} />
      {label}
    </label>
  ),
  Input: ({ onChange, ...props }: InputProps) => (
    <input {...props} onChange={(event) => onChange(event.currentTarget.value)} />
  ),
  ConfirmDialog: ({ open, description, onConfirm, onOpenChange }: ConfirmDialogProps) =>
    open ? (
      <div>
        {description}
        <button type="button" onClick={onConfirm}>
          Confirm
        </button>
        <button type="button" onClick={() => onOpenChange(false)}>
          Cancel
        </button>
      </div>
    ) : null,
}))

const listing = { items: setupFixture.items.map((item) => ({ ...item, id: item.kind })), unread: [] }
const call = vi.fn(async (_id: string, _input: unknown): Promise<unknown> => listing)
const host = { iii: { call } } as unknown as Host
let root: Root

// Newer versions of Node have a storage of their own that hides jsdom's.
function storage() {
  const kept = new Map<string, string>()
  return {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => void kept.set(key, value),
    removeItem: (key: string) => void kept.delete(key),
    get length() {
      return kept.size
    },
    toJSON: () => Object.fromEntries(kept),
  }
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('localStorage', storage())
  vi.stubGlobal('sessionStorage', storage())
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  call.mockReset()
})

const password = 'a test password'
const start = () => act(async () => root.render(<MineView host={host} nav={null} onOpenEntry={vi.fn()} />))
const page = () => document.body.textContent
const click = (text: string) =>
  act(async () => {
    const button = [...document.querySelectorAll('button')].find((el) => el.textContent === text)
    expect(button?.disabled, text).toBe(false)
    button!.click()
  })
const tick = (text: string) =>
  [...document.querySelectorAll('label')]
    .filter((el) => el.textContent?.includes(text))
    .map((el) => el.querySelector('input') as HTMLInputElement)[0]
const typePassword = (text: string) =>
  act(() => {
    const field = document.querySelector('input[type=password]')!
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, text)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })
const choose = (file: File) =>
  act(() => {
    const picker = document.querySelector('input[type=file]')!
    Object.defineProperty(picker, 'files', { value: [file], configurable: true })
    picker.dispatchEvent(new Event('change', { bubbles: true }))
  })
const row = (id: string, fields: Partial<SetupRow> = {}): SetupRow => ({
  id,
  kind: 'setting',
  name: id,
  state: 'new',
  harmless: true,
  here: {},
  theirs: { '': 'true' },
  programs: [],
  hidden_characters: false,
  ...fields,
})
const browser = (name: string, value: string) =>
  row('browser_setting:' + name, { name, kind: 'browser_setting', theirs: { '': value } })
const review = (rows: SetupRow[]) => ({ rows, made_at: 1234, sum: 'as seen', left_out: ['One was left out.'] })

async function look(rows: SetupRow[] | Error) {
  await start()
  await click('Open a file')
  expect(document.querySelector('input[type=password]')?.getAttribute('autocomplete')).toBe('off')
  choose(new File(['abc'], 'setup.age'))
  typePassword(password)
  if (rows instanceof Error) call.mockRejectedValueOnce(rows)
  else call.mockResolvedValueOnce(review(rows))
  await act(async () => {
    const button = [...document.querySelectorAll('button')].find((el) => el.textContent === 'Look inside')
    button!.click()
    await vi.waitFor(() => expect(call).toHaveBeenCalledWith('directory::mine::look', { file: 'YWJj', password }))
    await new Promise((done) => setTimeout(done))
  })
}

it('suggests independent passwords of 28 readable random characters', () => {
  const first = suggestPassword()
  expect(first).toMatch(/^(?:[ACDEFHJKMNPW3479]{4}-){6}[ACDEFHJKMNPW3479]{4}$/)
  expect(first).not.toEqual(suggestPassword())
})

it('saves only checked groups and browser values, leaving learned instructions and memories out by default', async () => {
  localStorage.setItem('iii-theme', 'dark')
  const create = vi.fn(() => 'blob:test')
  const revoke = vi.fn()
  vi.useFakeTimers()
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = create
      static revokeObjectURL = revoke
    },
  )
  const download = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {})
  await start()
  await click('Save as a file')
  for (const title of [
    'Instructions',
    'Skills',
    'Agents',
    'Settings',
    'Secrets',
    'Theme',
    'DEMO_KEY',
    'Keep it short',
  ]) {
    expect(tick(title).checked, title).toBe(true)
  }
  expect(tick('Learned from your chats').checked).toBe(false)
  expect(tick('All memories').checked).toBe(false)
  expect(document.querySelectorAll('[aria-label=Memories] input')).toHaveLength(1)
  act(() => tick('Agents').click())
  expect(tick('reviewer').checked).toBe(false)
  expect(document.querySelector('input[type=password]')?.getAttribute('autocomplete')).toBe('new-password')
  typePassword('1234567890𐐷')
  expect(page()).toContain('at least 12')
  expect(document.querySelector<HTMLButtonElement>('button[variant=primary]')?.disabled).toBe(true)
  typePassword(password)
  call.mockResolvedValueOnce({ file: 'YWJj', items: 5, left_out: ['First reason.', 'Second reason.'] })
  await click('Download file')
  expect(call).toHaveBeenLastCalledWith('directory::mine::save', {
    ids: ['instruction', 'skill', 'setting', 'secret'],
    browser_settings: { 'iii-theme': 'dark' },
    password,
  })
  expect(download.mock.instances[0]).toHaveProperty(
    'download',
    expect.stringMatching(/^my-setup-\d{4}-\d{2}-\d{2}\.age$/),
  )
  expect(create).toHaveBeenCalledWith(expect.any(Blob))
  vi.advanceTimersByTime(1000)
  expect(revoke).toHaveBeenCalledWith('blob:test')
  expect(page()).toContain('Saved 5 items')
  expect(page()).toContain('First reason.Second reason.')
  expect(document.querySelector('input')).toBeNull()
})

it('rejects oversize files before reading them', async () => {
  await start()
  await click('Open a file')
  const file = new File([], 'large.age')
  Object.defineProperty(file, 'size', { value: 16 * 1024 * 1024 + 1 })
  const read = vi.spyOn(FileReader.prototype, 'readAsArrayBuffer')
  choose(file)
  expect(page()).toContain('too large')
  expect(read).not.toHaveBeenCalled()
})

it('explains a wrong password without exposing the request', async () => {
  await look(Error('handler error: The password is not the right one, or the file is damaged.'))
  expect(page()).toContain('The password is not the right one')
  expect(page()).not.toContain('handler error')
  expect(page()).not.toContain(password)
})

it('renders untrusted content literally, shows both sides and submits only checked ids with the seen sum', async () => {
  const unsafe = '<img onerror="bad()">'
  await look([
    row('first'),
    row('identical', { state: 'same' }),
    row('same2', { state: 'same' }),
    row('secret', { kind: 'secret', state: 'only_named', harmless: false }),
    row('skill', {
      kind: 'skill',
      name: 'a\u200bb',
      harmless: false,
      programs: ['run.sh'],
      hidden_characters: true,
      theirs: { 'run\u202e.sh': unsafe + '\u{e0001}' },
    }),
    row('changed', { state: 'differs', here: { '': 'old' }, theirs: { '': 'new' } }),
  ])
  expect(tick('first').checked).toBe(true)
  expect(tick('changed').checked).toBe(false)
  expect(tick('Skill').checked).toBe(false)
  expect(document.querySelectorAll('input')).toHaveLength(3)
  for (const message of [
    '2 are the same here already',
    'Only the name.',
    'One was left out.',
    unsafe,
    'a⟨U+200B⟩b',
    'run⟨U+202E⟩.sh',
    '⟨U+E0001⟩',
    'Hidden characters',
    'Brings programs: run.sh',
    'old',
    'new',
  ]) {
    expect(page()).toContain(message)
  }
  expect(document.querySelector('img,a')).toBeNull()
  act(() => tick('changed').click())
  call.mockResolvedValueOnce({ taken: 1, left: ['Another edit stayed.'] })
  await click('Take over 2 items')
  expect(call).toHaveBeenCalledWith('directory::mine::take', {
    ids: ['first', 'changed'],
    file: 'YWJj',
    password,
    sum: 'as seen',
  })
  expect(page()).toContain('Took over 1 item.')
  expect(page()).toContain('Another edit stayed.')
  expect(page()).not.toContain(unsafe)
})

it('writes nothing on a stale review and lets the person look again', async () => {
  await look([browser('iii-theme', 'dark')])
  call.mockRejectedValueOnce(Error('handler error: ' + changed))
  await click('Take over 1 item')
  expect(localStorage.length).toBe(0)
  expect(sessionStorage.length).toBe(0)
  call.mockResolvedValueOnce(review([row('replacement')]))
  await click('Look again')
  expect(tick('replacement').checked).toBe(true)
  expect(call).toHaveBeenCalledTimes(4)
})

it('never takes an unknown key or invalid browser value, confirms undo and keeps later edits', async () => {
  localStorage.setItem('iii-theme', 'light')
  localStorage.setItem('iii-ui-sounds-enabled', 'true')
  await look([
    row('first'),
    browser('iii-theme', 'dark'),
    browser('iii-send-key', 'alt-enter'),
    browser('iii-ui-sounds-enabled', 'true'),
    browser('iii-new-chat-mode', 'page'),
    browser('iii-completion-bell-enabled', 'maybe'),
    browser('unrelated', '1'),
    browser('__proto__', 'true'),
  ])
  expect(tick('Theme').checked).toBe(false)
  expect(page()).toContain('1 is the same')
  expect(page()).toContain('unrelated')
  expect(page()).toContain('iii-completion-bell-enabled')
  act(() => tick('Theme').click())
  call.mockResolvedValueOnce({ taken: 1, left: [], way_back: 'w1' })
  call.mockResolvedValue({ ...listing, way_back: { id: 'w1', at: 5 } })
  await click('Take over 4 items')
  expect(localStorage.getItem('iii-theme')).toBe('dark')
  expect(localStorage.getItem('iii-send-key')).toBe('alt-enter')
  expect(localStorage.getItem('unrelated')).toBeNull()
  expect(localStorage.getItem('__proto__')).toBeNull()
  expect(localStorage.getItem('iii-completion-bell-enabled')).toBeNull()
  expect(sessionStorage.length).toBe(1)
  expect(JSON.stringify(sessionStorage)).not.toMatch(/dark|alt-enter|YWJj|a test password/)
  expect(page()).toContain('Reload')
  localStorage.setItem('iii-new-chat-mode', 'dialog')
  await click('Take it back')
  expect(page()).toContain('Anything you changed since stays')
  expect(call).not.toHaveBeenCalledWith('directory::mine::back', expect.anything())
  await click('Cancel')
  expect(localStorage.getItem('iii-theme')).toBe('dark')
  await click('Take it back')
  call.mockResolvedValueOnce({ taken: 1, left: ['Some changes stayed.'] })
  await click('Confirm')
  expect(call).toHaveBeenCalledWith('directory::mine::back', { id: 'w1' })
  expect(localStorage.getItem('iii-theme')).toBe('light')
  expect(localStorage.getItem('iii-send-key')).toBeNull()
  expect(localStorage.getItem('iii-new-chat-mode')).toBe('dialog')
  expect(page()).toContain('Some changes stayed.')
  expect(sessionStorage.length).toBe(0)
})

it('offers the way back in a new tab, and undoes a later file of another tab first', async () => {
  call.mockResolvedValue({ ...listing, way_back: { id: 'later', at: 5 } })
  localStorage.setItem('iii-theme', 'dark')
  sessionStorage.setItem(
    'iii-directory:my-setup:before',
    JSON.stringify({ worker: 'earlier', settings: [{ key: 'iii-theme', before: null, digest: '0' }] }),
  )
  await start()
  await click('Take it back')
  call.mockResolvedValueOnce({ taken: 2, left: [] })
  await click('Confirm')
  expect(call).toHaveBeenCalledWith('directory::mine::back', { id: 'later' })
  expect(localStorage.getItem('iii-theme')).toBe('dark')
  expect(sessionStorage.length).toBe(1)
})

it('shows all memories under one tick, off at first', async () => {
  const memory = (text: string) =>
    row('memory:' + text, { kind: 'memory', name: '', harmless: false, theirs: { '': text } })
  await look([memory('Likes tables.'), memory('Ships on Tue\u200bsdays.'), { ...memory('Known.'), state: 'same' }])
  expect(document.querySelectorAll('input')).toHaveLength(1)
  expect(tick('2 memories').checked).toBe(false)
  expect(page()).toContain('Ships on Tue⟨U+200B⟩sdays.')
  act(() => tick('2 memories').click())
  call.mockResolvedValueOnce({ taken: 2, left: [], way_back: 'w2' })
  await click('Take over 2 items')
  expect(call).toHaveBeenCalledWith(
    'directory::mine::take',
    expect.objectContaining({ ids: ['memory:Likes tables.', 'memory:Ships on Tue\u200bsdays.'] }),
  )
})
