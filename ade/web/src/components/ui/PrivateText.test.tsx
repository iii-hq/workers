// @vitest-environment jsdom
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { madeUpText, PrivateSentence, PrivateText } from './PrivateText'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const EMAIL = 'ana.lopez@example.com'
let box: HTMLDivElement
let root: Root

beforeEach(() => {
  box = document.body.appendChild(document.createElement('div'))
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  box.remove()
})

const render = (ui: React.ReactElement) => act(() => root.render(ui))
const detail = () => box.querySelector('[data-private]') as HTMLElement
const pointer = (type: 'over' | 'out', pointerType: string) =>
  act(() => {
    const event = new MouseEvent(`pointer${type}`, {
      bubbles: true,
      relatedTarget: document.body,
    })
    Object.defineProperty(event, 'pointerType', { value: pointerType })
    detail().dispatchEvent(event)
  })
const click = () => act(() => detail().click())

describe('madeUpText', () => {
  it('keeps the shape and nothing else, and is the same while the page lives', async () => {
    const made = madeUpText(EMAIL)
    expect(made).toMatch(/^\w{3}\.\w{5}@\w{7}\.\w{3}$/)
    expect(made).not.toBe(EMAIL)
    expect(madeUpText(EMAIL)).toBe(made)
    // Another page gives another text, so nobody finds the value by trying all.
    vi.resetModules()
    const other = await import('./PrivateText')
    expect(other.madeUpText(EMAIL)).not.toBe(made)
    expect(madeUpText('100.64.0.7:49134')).toMatch(
      /^\w{3}\.\w{2}\.\w\.\w:\w{5}$/,
    )
  })
})

describe('PrivateText', () => {
  it('has nothing real in the page until the pointer is on it', () => {
    render(<PrivateText value={EMAIL} what="email" />)
    expect(box.innerHTML).not.toContain(EMAIL)
    expect(detail().getAttribute('aria-label')).toBe('Show email')
    pointer('over', 'mouse')
    expect(box.textContent).toContain(EMAIL)
    pointer('out', 'mouse')
    expect(box.innerHTML).not.toContain(EMAIL)
  })

  it('a tap shows it and the next one hides it', () => {
    render(<PrivateText value={EMAIL} what="email" />)
    pointer('over', 'touch')
    expect(box.innerHTML).not.toContain(EMAIL)
    click()
    expect(detail().getAttribute('aria-label')).toBe(`${EMAIL} (email)`)
    expect(detail().getAttribute('aria-pressed')).toBe('true')
    click()
    expect(box.innerHTML).not.toContain(EMAIL)
  })

  it('starts covered again for another value', () => {
    render(<PrivateText value={EMAIL} what="email" />)
    click()
    expect(box.textContent).toContain(EMAIL)
    render(<PrivateText value="bo@example.com" what="email" />)
    expect(box.innerHTML).not.toContain('bo@example.com')
  })

  it('inside a button it is no second control and leaves the click alone', () => {
    const pick = vi.fn()
    render(
      <button type="button" onClick={pick}>
        <PrivateText nested value={EMAIL} what="email" />
      </button>,
    )
    expect(box.querySelectorAll('button')).toHaveLength(1)
    expect(box.textContent).toContain('email hidden')
    click()
    expect(pick).toHaveBeenCalledOnce()
    expect(box.innerHTML).not.toContain(EMAIL)
  })
})

describe('PrivateSentence', () => {
  it('covers each detail and leaves the words', () => {
    render(
      <PrivateSentence
        text="Signed in as bo@example.com instead of ana@example.com."
        values={['ana@example.com', 'bo@example.com', null]}
        what="email"
      />,
    )
    expect(box.querySelectorAll('[data-private="hidden"]')).toHaveLength(2)
    expect(box.innerHTML).not.toContain('@example.com')
    expect(box.textContent).toMatch(/^Signed in as .* instead of .*\.$/)
  })

  it('is the plain text when there is nothing to cover', () => {
    render(<PrivateSentence text="Local." values={[null, '']} what="email" />)
    expect(box.innerHTML).toBe('Local.')
  })
})

/** The fields that hold a personal detail, wherever they come from. */
const FIELD = String.raw`(?:email|username|login|organization|ip_address|ipAddress|sentTo)`
/** Written out as text, in a tooltip or in a name a reader hears. */
const OPEN = [
  new RegExp(
    String.raw`(?:^\s*|>|\s)\{\s*(?:[\w?]+\.)*${FIELD}\b(?:\s*(?:\?\?|\|\|)[^}]*)?\s*\}`,
  ),
  new RegExp(String.raw`\b(?:title|aria-label|alt)=\{[^}]*\b${FIELD}\b`),
  new RegExp(String.raw`\$\{\s*(?:[\w?]+\.)*${FIELD}\b`),
]
const isOpen = (line: string) =>
  !/^\s*(?:\/\/|\*|\/\*|\{\/\*)/.test(line) &&
  OPEN.some((pattern) =>
    pattern.test(line.replace(/\b(?:value|values|key)=\{[^}]*\}/g, '')),
  )

it('knows a detail written out from a covered one', () => {
  for (const line of [
    '<span>{account.email}</span>',
    '  {worker.ip_address}',
    "{a.email ?? 'nobody'}",
    '<p title={worker.ipAddress}>',
    '<b aria-label={`Mail ${user.login}`}>',
    'const text = `Signed in as ${user?.email}`',
  ])
    expect(isOpen(line), line).toBe(true)
  for (const line of [
    '<PrivateText value={account.email} what="email" />',
    '// shows {a.email} later',
    'email: account.email,',
    '<Row label="Email">',
  ])
    expect(isOpen(line), line).toBe(false)
})

it('no component writes a detail out', () => {
  const src = join(import.meta.dirname, '../..')
  const open = readdirSync(src, { recursive: true, encoding: 'utf8' })
    .filter(
      (file) =>
        file.endsWith('.tsx') &&
        !/\.(test|stories)\.tsx$/.test(file) &&
        // The address somebody just typed, to check it for a slip.
        file !== 'components/EmailPrompt.tsx',
    )
    .flatMap((file) =>
      readFileSync(join(src, file), 'utf8')
        .split('\n')
        .filter(isOpen)
        .map((line) => `${file}: ${line.trim()}`),
    )
  expect(open).toEqual([])
})
