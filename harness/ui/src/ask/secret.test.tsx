// @vitest-environment jsdom
/** The private card for a secret: what is typed reaches the store and nothing else, and the card always says where it stands. */
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act, type ComponentProps, type ReactElement, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const drawn = vi.hoisted(() => ({ form: 0 }))

vi.mock('@iii-dev/console-ui', () => ({
  Badge: 'span',
  Checkbox: 'input',
  Button: ({ size, variant, ...props }: ComponentProps<'button'> & { size?: string; variant?: string }) => {
    drawn.form += 1
    return <button {...props} />
  },
  Input: ({ onChange, ...props }: Omit<ComponentProps<'input'>, 'onChange'> & { onChange: (next: string) => void }) => (
    <input {...props} onChange={(event) => onChange(event.currentTarget.value)} />
  ),
  ShadcnTextarea: (props: ComponentProps<'textarea'>) => <textarea {...props} />,
  Tooltip: ({ children }: { children?: ReactNode }) => children,
  TooltipTrigger: ({ render }: { render: ReactElement }) => render,
  TooltipContent: () => null,
}))

import { createAskRenderer } from '.'
import { KEPT_KEYS_EVENT, SECRET_CARD_EVENT } from './secret/kept-keys'
import AGREED from './secret/kept-keys.json'
import { detectPastedSecret } from './secret/secretRequest'

const NOW = Date.parse('2027-01-05T09:00:00Z')
/** Made up, and in no fixture: wherever it turns up, the card put it there. */
const MARKER = 'zebra-quartz-41f7-MARKER'
/** The shape of a GitHub token, made up. */
const KEY = `ghp_${'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd'}`

const ONE = [{ name: 'NPM_TOKEN', label: 'npm token', secret: true, optional: false }]
const LOGIN = [
  { name: 'SHOP_USER', label: 'User name', secret: false, optional: false },
  { name: 'SHOP_PASSWORD', label: 'Password', secret: true, optional: false },
  { name: 'SHOP_CODE', label: 'Backup code', secret: true, optional: true },
]
const COMMAND = { command: 'npm', args: ['publish', '--tag', 'next release'], cwd: '/work/app' }
const SECRET = {
  request_id: 'req_0123456789abcdef',
  label: 'npm token',
  reason: 'Publishes the package.',
  fields: ONE,
  reader: 'ide',
  command: COMMAND,
  expires_at: NOW + 10 * 60_000,
}
/** What stands in the chat: never what the card shows. */
const IN_CHAT = { ...SECRET, label: 'chat label', command: { command: 'chat-command', args: [], cwd: '/chat' } }
const TERMS =
  "Goes to this command, once, within the next hour. The agent isn't shown it. But it can change what this command runs, and this command, or another one it runs meanwhile, can show it the value."

class WireError extends Error {
  constructor(
    readonly code: string,
    message = `refused: ${MARKER}`,
  ) {
    super(message)
  }
}

type Payload = Record<string, any>

/** The harness and the `secrets` worker, as far as the card talks to them. */
function world(secret: Payload = {}) {
  const { request_id, command, reader, expires_at, ...card }: Payload = { ...SECRET, ...secret }
  const target = { request_id, command, reader, expires_at }
  const ids = { session_id: 's1', question_id: 'q1', turn_id: 't1' }
  const entry: Payload = { ...ids, state: 'open', asked_at: NOW, secret: card }
  const once = new Map<string, Payload>()
  const forgotten = new Set<string>()
  const calls: { id: string; input: Payload }[] = []
  const observers = new Set<(event: unknown) => void>()
  /** Overrides by function: runs before the ordinary answer, which `next` gives. */
  const on: Record<string, (input: Payload, next: () => unknown) => unknown> = {}
  const at = { harness: undefined as string | undefined }
  const connection = { set: (_state: string) => {} }

  const answer = (id: string, input: Payload): unknown => {
    switch (id) {
      case 'harness::ask::list':
        return { entries: [{ ...entry }] }
      case 'harness::ask::secret-card':
        if (entry.state !== 'open') throw new WireError('REFUSED')
        return target
      case 'harness::ask::answer':
        if (entry.state !== 'open') throw new WireError('ALREADY_ANSWERED')
        entry.state = input.dismissed ? 'dismissed' : 'answered'
        return { ...entry }
      case 'secrets::once::status':
        if (forgotten.has(input.request_id)) return { state: 'forgotten' }
        return { state: once.has(input.request_id) ? 'saved' : 'unknown' }
      case 'secrets::once::set':
        if (once.has(input.request_id) || forgotten.has(input.request_id)) throw new WireError('ONCE_EXISTS')
        once.set(input.request_id, input)
        return { refs: {}, expires_at: NOW + 3_600_000 }
      case 'secrets::list':
        return { secrets: [] }
      case 'session::get':
        return { meta: { session_id: 's1', title: 'Release day', harness: at.harness } }
      case 'harness::harnesses::list':
        return {
          harnesses: [
            { id: 'iii', name: 'iii' },
            { id: 'claude-code', name: 'Claude Code' },
          ],
        }
      default:
        throw new Error(`unexpected ${id}`)
    }
  }
  const call = async (id: string, input: Payload = {}) => {
    calls.push({ id, input: structuredClone(input) })
    const next = () => answer(id, input)
    return on[id] ? on[id](input, next) : next()
  }
  const iii = {
    browserId: 'tab',
    call,
    on: (_id: string, handler: (event: unknown) => void) => {
      observers.add(handler)
      return () => observers.delete(handler)
    },
    observe: () => () => {},
    addConnectionStateListener: (listener: (state: unknown) => void) => {
      connection.set = listener
      listener('connected')
      return () => {}
    },
  }
  const message = {
    id: 'm',
    role: 'function-call',
    functionId: 'harness::ask::secret',
    output: { content: [], details: { status: 'awaiting_answer', ...ids, secret: IN_CHAT } },
  } as unknown as FunctionCallMessage
  return {
    host: { iii } as unknown as Host,
    message,
    entry,
    target,
    once,
    forgotten,
    calls,
    on,
    connection,
    chat: at,
    sent: (id: string) => calls.filter((each) => each.id === id).map((each) => each.input),
    announce: () =>
      act(async () => {
        for (const each of observers) each({ session_id: 's1' })
      }),
  }
}
type World = ReturnType<typeof world>

let roots: Root[]
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: NOW })
  roots = []
})
afterEach(async () => {
  await act(async () => {
    for (const root of roots) root.unmount()
  })
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const wait = (ms: number) => act(async () => vi.advanceTimersByTimeAsync(ms))

/** The card in a chat with a message box, as the console draws one. */
async function open(at: World, chat = 's1') {
  const section = document.body.appendChild(document.createElement('section'))
  section.setAttribute('data-chat-session-id', chat)
  section.innerHTML = '<div data-card></div><div class="learn-iii-composer"><p contenteditable tabindex="0"></p></div>'
  const box = section.querySelector('[data-card]') as HTMLElement
  const composer = section.querySelector('p') as HTMLElement
  const root = createRoot(box)
  roots.push(root)
  await act(async () => root.render(createAskRenderer(at.host).tryRender(at.message)))
  await wait(0)
  const field = (label = 'npm token') => {
    const id = [...box.querySelectorAll('label')].find((each) => each.textContent === label)?.htmlFor
    return (id ? document.getElementById(id) : null) as HTMLInputElement
  }
  const button = (name: string) =>
    [...box.querySelectorAll('button')].find((each) => (each.getAttribute('aria-label') ?? each.textContent) === name)
  const type = async (text: string, label?: string) => {
    const input = field(label)
    const proto = input instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype
    await act(async () => {
      Object.getOwnPropertyDescriptor(proto, 'value')?.set?.call(input, text)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
  }
  const press = async (name: string) => {
    const target = button(name)
    if (!target) throw new Error(`no button ${name}: ${box.textContent}`)
    await act(async () => target.click())
    await wait(0)
  }
  const submit = () => act(async () => void box.querySelector('form')?.requestSubmit())
  return { box, section, composer, root, field, button, type, press, submit, text: () => box.textContent ?? '' }
}

async function paste(target: Element, text: string) {
  const event = Object.assign(new Event('paste', { bubbles: true, cancelable: true }), {
    clipboardData: { types: ['text/plain'], getData: (type: string) => (type === 'text/plain' ? text : '') },
  })
  vi.stubGlobal('ClipboardEvent', Event)
  await act(async () => void target.dispatchEvent(event))
  return event
}

describe('a card the person opened for a command that failed', () => {
  /** Its row in the chat: which card stands there, and nothing else. */
  const inRow = (at: World, question_id = at.entry.question_id) => {
    Object.assign(at.message, {
      input: {},
      output: { content: [], details: { status: 'awaiting_answer', session_id: 's1', question_id } },
    })
    return at
  }

  it('names no agent as the one who asks, and never says that the person opened it', async () => {
    const reason = "This command failed, and its output says that NPM_TOKEN isn't set. Any program can print that."
    const at = inRow(world({ for_call: 'c1', label: 'NPM_TOKEN', reason, fields: [{ ...ONE[0], label: 'NPM_TOKEN' }] }))
    const card = await open(at)
    expect(card.text()).toContain('A command says that it lacks a secret')
    expect(card.text()).toContain(reason)
    expect(card.text()).not.toMatch(/asks for a secret|In its own words|[Yy]ou opened/)
    await card.type(MARKER, 'NPM_TOKEN')
    await card.press('Save')
    expect(at.sent('secrets::once::set')).toHaveLength(1)
    expect(at.sent('harness::ask::answer')[0]).not.toHaveProperty('turn_id')
  })

  it('tells nobody about a "Not now", and says so', async () => {
    const at = inRow(world({ for_call: 'c1' }))
    at.on['harness::ask::answer'] = () => new Promise(() => {})
    const card = await open(at)
    await card.press('Not now')
    expect(card.text()).toContain('Closing…')
    expect(card.text()).not.toContain('Telling the agent')
  })

  it('shows no form for a row without a card behind it', async () => {
    const at = inRow(world(), 'none')
    at.on['harness::ask::list'] = () => ({ entries: [] })
    const card = await open(at)
    expect(card.box.querySelector('form, input')).toBeNull()
    expect(at.sent('harness::ask::secret-card')).toEqual([])
  })
})

describe('what the card shows', () => {
  it('says who asks, for what and why, for which command and how long, before the field and tied to it', async () => {
    const card = await open(world())
    expect(card.text()).toContain('The agent asks for a secret')
    expect(card.text()).toContain('10 min left')
    const quote = card.box.querySelector('blockquote') as HTMLElement
    expect(quote.textContent).toBe('npm tokenPublishes the package.')
    const command = card.box.querySelector('pre') as HTMLElement
    const described = (card.field().getAttribute('aria-describedby') ?? '')
      .split(' ')
      .map((id) => document.getElementById(id) as HTMLElement)
    const terms = described.find((each) => each.textContent === TERMS) as HTMLElement
    for (const part of [quote, command, terms]) {
      expect(described.some((each) => each.contains(part))).toBe(true)
      expect(part.compareDocumentPosition(card.field())).toBe(Node.DOCUMENT_POSITION_FOLLOWING)
    }
    expect(described.map((each) => each.textContent)).toContain('Goes into NPM_TOKEN')
    expect(card.field().type).toBe('password')
    expect(card.button('Show npm token')?.getAttribute('aria-pressed')).toBe('false')
  })

  it.each(['npm', 'sh'])(
    'says the same about every command, and never that the agent cannot see it: %s',
    async (command) => {
      const card = await open(world({ command: { command, args: ['-c', 'x'], cwd: '/work' } }))
      expect(card.text()).toContain(TERMS)
      expect(card.text()).not.toMatch(/never see|not see|can't see/)
      expect(card.box.querySelector('[role=alert]')).toBeNull()
    },
  )

  it('is drawn from the entry, never from what stands in the chat', async () => {
    const at = world()
    const card = await open(at)
    expect(card.text()).toContain('npm publish')
    expect(card.text()).not.toMatch(/chat label|chat-command/)
    at.on['harness::ask::list'] = () => ({ entries: [] })
    at.on['harness::ask::settlements'] = () => ({ settlements: [] })
    const none = await open(at)
    expect(none.text()).toBe('Secret · closed')
    expect(none.box.querySelector('form')).toBeNull()
  })

  it('asks for several values on one card, and saves only once each required one is there', async () => {
    const at = world({ label: 'Shop login', fields: LOGIN })
    const card = await open(at)
    expect(card.field('User name').type).toBe('text')
    expect(card.field('Password').type).toBe('password')
    await card.type('sam', 'User name')
    expect(card.button('Save')?.disabled).toBe(true)
    await card.type('   ', 'Password')
    expect(card.button('Save')?.disabled).toBe(true)
    await card.type('pw', 'Password')
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields).toEqual([
      { name: 'SHOP_USER', value: 'sam', open: true, for: { ...COMMAND, var: 'SHOP_USER' } },
      { name: 'SHOP_PASSWORD', value: 'pw', for: { ...COMMAND, var: 'SHOP_PASSWORD' } },
    ])
  })

  it('links the page once, by its host, in a new tab, and only for http and https', async () => {
    const url = 'https://keys.example.com/new'
    const card = await open(world({ reason: `Make one at ${url}, then paste it.`, url }))
    const links = [...card.box.querySelectorAll('a')]
    expect(links.map((each) => [each.textContent, each.href, each.target, each.rel])).toEqual([
      ['keys.example.com', url, '_blank', 'noopener noreferrer'],
    ])
    const bad = await open(world({ url: 'javascript:alert(1)' }))
    expect(bad.box.querySelector('a')).toBeNull()
  })

  it('shows no field until the harness has said where the value goes', async () => {
    const at = world()
    let say = () => {}
    at.on['harness::ask::secret-card'] = (_, next) => new Promise((done) => (say = () => done(next())))
    const card = await open(at)
    expect(card.text()).toContain('The agent asks for a secret')
    expect(card.box.querySelector('pre')).toBeNull()
    expect(card.text()).toContain('Loading the command…')
    expect(card.box.querySelector('input')).toBeNull()
    expect(card.button('Save')).toBeUndefined()
    await act(async () => say())
    expect(card.text()).toContain('npm publish')
    expect(card.field()).not.toBeNull()
    expect(at.sent('harness::ask::secret-card')).toEqual([{ session_id: 's1', question_id: 'q1' }])
  })

  it('shows one line when the harness does not say it, and asks again on a click', async () => {
    const at = world()
    at.on['harness::ask::secret-card'] = () => {
      throw new WireError('TIMEOUT')
    }
    const card = await open(at)
    expect(card.box.querySelector('form')).toBeNull()
    expect(card.box.querySelector('[role=status]')?.textContent).toBe('npm token · its command could not be loaded')
    delete at.on['harness::ask::secret-card']
    await card.press('Try again')
    expect(card.field()).not.toBeNull()
  })

  it('shows the command but no field while no worker runs commands, and asks again on a click', async () => {
    const at = world({ reader: null })
    const card = await open(at)
    expect(card.text()).toContain('npm publish')
    expect(card.box.querySelector('[role=alert]')?.textContent).toBe('No worker here runs commands with a secret.')
    expect(card.box.querySelector('input')).toBeNull()
    expect(card.button('Save')).toBeUndefined()
    await card.press('Try again')
    expect(card.box.querySelector('input')).toBeNull()
    at.target.reader = 'ide'
    await card.press('Try again')
    expect(card.box.querySelector('[role=alert]')).toBeNull()
    await card.type('v')
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].reader).toBe('ide')
  })

  it('can still be declined, and still tells of a value saved before, while no worker runs commands', async () => {
    const at = world({ reader: null })
    const card = await open(at)
    await card.press('Not now')
    expect(card.text()).toBe('npm token · declined')
    const before = world({ reader: null })
    before.once.set(SECRET.request_id, {})
    expect((await open(before)).text()).toBe('npm token · saved for this command, once')
    expect(before.sent('harness::ask::answer')[0].secret).toEqual({ saved: true })
  })

  it('says under a field that is not hidden that the agent may see it, and ties it to the field', async () => {
    const card = await open(world({ label: 'Shop login', fields: LOGIN }))
    const said = (label: string) =>
      (card.field(label).getAttribute('aria-describedby') ?? '')
        .split(' ')
        .map((id) => document.getElementById(id)?.textContent)
    expect(said('User name')).toContain('Not hidden: the agent may see this.')
    expect(said('Password')).not.toContain('Not hidden: the agent may see this.')
    expect(card.text().split('Not hidden')).toHaveLength(2)
  })

  it.each([
    ['is not there', () => new WireError('function_not_found'), 'too old for this'],
    ['does not answer', () => new WireError('TIMEOUT'), 'No answer from the secrets worker.'],
  ])('shows no field when the store %s', async (_, error, said) => {
    const at = world()
    at.on['secrets::once::status'] = () => {
      throw error()
    }
    const card = await open(at)
    expect(card.text()).toContain(said)
    expect(card.box.querySelector('input')).toBeNull()
  })

  it('shows the whole command and its folder, whatever is in them', async () => {
    const args = ['publish', 'next release', 'a\u202eb\u2800\u3164', 'x\ny']
    const card = await open(world({ command: { command: 'npm', args, cwd: '/work/my  app ' } }))
    expect(card.box.querySelector('pre')?.textContent).toBe(
      String.raw`npm publish 'next release' $'a\u202eb\u2800\u3164' $'x\ny'`,
    )
    expect(card.text()).toContain("in '/work/my  app '")
    expect(card.text()).toContain('1 line break')
  })

  it('says how long a long command is', async () => {
    const card = await open(world({ command: { ...COMMAND, args: ['x'.repeat(500)] } }))
    expect(card.text()).toContain('504 characters')
    expect((await open(world())).text()).not.toContain('characters')
  })

  it.each([
    ['command', { command: 'n\u0440m' }, 'n\u0440m'],
    ['arguments', { args: ['publish', 'to g\u043e\u043egle'] }, 'g\u043e\u043egle'],
    ['folder', { cwd: '/work/\u0430pp' }, '/work/\u0430pp'],
    ['arguments, wholly in another alphabet', { args: ['\u0441\u043e\u0440\u0443'] }, '\u0441\u043e\u0440\u0443'],
    ['arguments, a Latin one drawn like another', { args: ['g\u0131t'] }, 'g\u0131t'],
    ['folder, a division slash', { cwd: '/work\u2215app' }, '/work\u2215app'],
    ['arguments, a fullwidth slash', { args: ['a\uff0fb'] }, 'a\uff0fb'],
    ['arguments, a letter colon', { args: ['https\ua789//x'] }, 'https\ua789//x'],
  ])('names a word with an unusual character in the %s', async (_, more, word) => {
    const card = await open(world({ command: { ...COMMAND, ...more } }))
    expect(card.box.querySelector('.harness-ui-secret-unusual')?.textContent).toBe(`Unusual characters in: ${word}`)
  })

  it('names no plain word, and none twice whose characters are written out', async () => {
    for (const args of [COMMAND.args, ['a\u3164b', 'x\u202ey']]) {
      expect((await open(world({ command: { ...COMMAND, args } }))).text()).not.toContain('Unusual')
    }
  })

  it('keeps each word to itself, and writes out marks piled on a letter', async () => {
    const card = await open(
      world({ command: { command: '\u05d0', args: ['b', 'e\u0301\u0302\u0303\u0304'], cwd: '/\u05d1' } }),
    )
    const words = [...card.box.querySelectorAll('code bdi')].map((each) => each.textContent)
    expect(words).toEqual(["'\u05d0'", 'b', "$'e\u0301\u0302" + String.raw`\u0303\u0304'`, "'/\u05d1'"])
  })

  it.each([
    ['is missing', { command: undefined }],
    ['has no list of arguments', { command: { command: 'npm publish', cwd: '/work' } }],
    ['has no absolute folder', { command: { ...COMMAND, cwd: 'work' } }],
    ['would get it in something that is no variable', { fields: [{ ...ONE[0], name: 'token' }] }],
  ])('shows no form when the command %s', async (_, more) => {
    const card = await open(world(more))
    expect(card.box.querySelector('form')).toBeNull()
    expect(card.text()).toMatch(/can't be shown here|could not be loaded/)
  })

  it("names the harness that asks, never the chat, and the agent in iii's own", async () => {
    const at = world()
    at.chat.harness = 'claude-code'
    const card = await open(at)
    expect(card.text()).toContain('Claude Code asks for a secret')
    expect(card.text()).not.toContain('Release day')
    const own = world()
    own.chat.harness = 'iii'
    expect((await open(own)).text()).toContain('The agent asks for a secret')
  })

  it('shows one line without a form in a copied chat', async () => {
    const at = world()
    const card = await open(at, 's2')
    expect(card.text()).toBe('npm token · answer it in the chat that asked')
    expect(card.box.querySelector('form')).toBeNull()
    expect(at.sent('secrets::once::status')).toEqual([])
  })

  it.each([
    ['answered', {}, 'npm token · saved for this command, once'],
    ['dismissed', {}, 'npm token · declined'],
    ['expired', {}, 'npm token · not answered in time'],
    ['withdrawn', { withdraw: { reason: 'expired' } }, 'npm token · not answered in time'],
    ['withdrawn', { withdraw: { reason: 'turn_stopped' } }, 'npm token · closed'],
  ])('shows one line for an entry that is %s', async (state, more, line) => {
    const at = world()
    Object.assign(at.entry, { state }, more)
    const card = await open(at)
    expect(card.text()).toBe(line)
    expect(card.box.querySelector('form')).toBeNull()
  })
})

describe('typing', () => {
  it('shows and hides without losing the caret, and hides again on the next try', async () => {
    const at = world()
    at.on['secrets::once::set'] = () => {
      throw new WireError('ONCE_FULL')
    }
    const card = await open(at)
    await card.type('abcdef')
    card.field().focus()
    card.field().setSelectionRange(2, 4)
    await card.press('Show npm token')
    expect(card.field().type).toBe('text')
    expect([card.field().selectionStart, card.field().selectionEnd]).toEqual([2, 4])
    await card.press('Save')
    expect(card.field().type).toBe('password')
    expect(card.field().value).toBe('abcdef')
  })

  it('keeps password managers away, and leaves no text in a field that goes', async () => {
    const at = world()
    const card = await open(at)
    await card.type(MARKER)
    const field = card.field()
    expect(card.box.querySelector('form')?.getAttribute('autocomplete')).toBe('off')
    expect(field.getAttribute('autocomplete')).toBe('off')
    expect(field.hasAttribute('data-1p-ignore')).toBe(true)
    // What has this class stays out of the console's recording of sessions.
    expect(field.closest('.ph-no-capture')).not.toBeNull()
    at.entry.state = 'withdrawn'
    await at.announce()
    expect(card.box.contains(field)).toBe(false)
    expect(field.value).toBe('')
  })

  it('a second Enter while it is saving sends nothing', async () => {
    const at = world()
    at.on['secrets::once::set'] = () => new Promise(() => {})
    const card = await open(at)
    await card.type('v')
    // Both before the card is drawn again.
    await act(async () => {
      card.box.querySelector('form')?.requestSubmit()
      card.box.querySelector('form')?.requestSubmit()
    })
    await card.submit()
    expect(at.sent('secrets::once::set')).toHaveLength(1)
  })

  it('keeps the line breaks of a pasted key, hidden, and sends it as it was', async () => {
    const pem = '-----BEGIN KEY-----\r\nAAAA\r\n-----END KEY-----\n'
    const at = world()
    const card = await open(at)
    card.field().focus()
    await paste(card.field(), pem)
    expect(card.field().value).toBe('4 lines, hidden')
    expect(document.body.outerHTML).not.toContain('AAAA')
    expect(document.activeElement).toBe(card.field())
    await card.press('Show npm token')
    expect(card.field()).toBeInstanceOf(HTMLTextAreaElement)
    expect(card.field().value).toContain('AAAA')
    expect(document.body.outerHTML).not.toContain('AAAA')
    await card.press('Show npm token')
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields).toEqual([
      { name: 'NPM_TOKEN', value: pem, for: { ...COMMAND, var: 'NPM_TOKEN' } },
    ])
  })

  it('empties a hidden key of several lines with one key press', async () => {
    const card = await open(world())
    await paste(card.field(), 'a\nb')
    await act(async () => {
      card.field().dispatchEvent(new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true, cancelable: true }))
    })
    expect(card.field().value).toBe('')
    expect(card.button('Save')?.disabled).toBe(true)
  })

  it('points out a space or line break at an end, keeps it, and removes it on a click', async () => {
    const at = world()
    const card = await open(at)
    await paste(card.field(), ' abc\n')
    expect(card.text()).toContain('It starts with a space and ends with a line break.')
    await card.press('Remove it')
    expect(card.field().value).toBe('abc')
    await card.type('abc ')
    expect(card.text()).toContain('It ends with a space.')
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields[0].value).toBe('abc ')
  })

  it('refuses more than 64 KB, counted in bytes, before it is sent', async () => {
    const at = world()
    const card = await open(at)
    await card.type('é'.repeat(32 * 1024))
    expect(card.button('Save')?.disabled).toBe(false)
    await card.type(`${'é'.repeat(32 * 1024)}x`)
    expect(card.text()).toContain('over 64 KB')
    expect(card.button('Save')?.disabled).toBe(true)
    await card.submit()
    expect(at.sent('secrets::once::set')).toEqual([])
  })

  it('does not take the caret when it opens or when a try fails while the person types elsewhere', async () => {
    const at = world()
    let fail = (_: unknown) => {}
    at.on['secrets::once::set'] = () => new Promise((_, reject) => (fail = reject))
    const card = await open(at)
    expect(document.activeElement).toBe(document.body)
    await card.type('v')
    await card.press('Save')
    card.composer.focus()
    await act(async () => fail(new WireError('ONCE_FULL')))
    expect(card.field().value).toBe('v')
    expect(document.activeElement).toBe(card.composer)
  })

  it('takes a known kind of key pasted into the message box of its own chat', async () => {
    const card = await open(world())
    const event = await paste(card.composer, `${KEY}\n`)
    expect(event.defaultPrevented).toBe(true)
    expect(card.field().value).toBe(KEY)
  })

  it('leaves every other paste to the message box', async () => {
    const card = await open(world())
    const other = await open(world(), 's9')
    for (const [target, text] of [
      [card.composer, 'Use this one, please'],
      [card.composer, `Here it is: ${KEY}`],
      [other.composer, KEY],
    ] as const) {
      expect((await paste(target, text)).defaultPrevented).toBe(false)
    }
    expect(card.field().value).toBe('')
    await card.type('typed')
    expect((await paste(card.composer, KEY)).defaultPrevented).toBe(false)
    expect(card.field().value).toBe('typed')
  })
})

describe('nothing from the card reaches the message box', () => {
  /** The mark for a console that takes typing from anywhere in a chat. */
  const isPrivate = (from: Element | null) => from?.closest('[data-private-entry]') != null

  it('neither from its field nor from beside it, open or done', async () => {
    const card = await open(world())
    expect(isPrivate(card.field())).toBe(true)
    expect(isPrivate(card.box.querySelector('pre'))).toBe(true)
    expect(isPrivate(card.composer)).toBe(false)
    // What a browser focuses on a press beside the field.
    expect(card.box.querySelector('pre')?.closest<HTMLElement>('[tabindex]')?.tabIndex).toBe(-1)
    await card.type(MARKER)
    await card.submit()
    await wait(0)
    expect(card.box.querySelector('form')).toBeNull()
    expect(isPrivate(card.box.querySelector('[role="status"]'))).toBe(true)
  })

  it('nor what is typed on while it is saving, when the field is gone', async () => {
    const at = world()
    let fail = () => {}
    at.on['secrets::once::set'] = () =>
      new Promise((_, reject) => {
        fail = () => reject(new WireError('REFUSED'))
      })
    const card = await open(at)
    await card.type(MARKER)
    await act(async () => card.field().focus())
    const before = card.field()
    await card.submit()
    expect(before.isConnected).toBe(false)
    expect(isPrivate(document.activeElement)).toBe(true)
    await act(async () => fail())
    await wait(0)
    expect(document.activeElement).toBe(card.field())
  })
})

describe('a file on the card', () => {
  /** The console's own listeners: they attach what is dropped or pasted anywhere in a chat. */
  const attaching = (section: Element) => {
    const seen: string[] = []
    for (const type of ['dragenter', 'dragover', 'dragleave', 'drop', 'paste'])
      section.addEventListener(type, () => seen.push(type), true)
    return seen
  }
  const carry = async (target: Element, type: string, types: string[], text = '') => {
    const data = { types, dropEffect: 'copy', getData: () => text }
    const event = Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
      [type === 'paste' ? 'clipboardData' : 'dataTransfer']: data,
    })
    await act(async () => void target.dispatchEvent(event))
    return { event, data }
  }
  const FILE = ['text/plain', 'Files']

  it.each(['drop', 'paste'])('is refused in words and never reaches the chat: %s', async (type) => {
    const card = await open(world())
    const seen = attaching(card.section)
    await card.type('typed')
    for (const target of [card.field(), card.box.querySelector('pre') as Element]) {
      const { event } = await carry(target, type, FILE, 'id_ed25519')
      expect(event.defaultPrevented).toBe(true)
    }
    expect(seen).toEqual([])
    expect(card.box.querySelector('[role=alert]')?.textContent).toBe(
      "A file can't go in here. Open it and paste its text.",
    )
    expect(card.field().value).toBe('typed')
  })

  it('can be let go on it, which a browser allows only where dragging over is taken', async () => {
    const card = await open(world())
    const seen = attaching(card.section)
    const { event, data } = await carry(card.field(), 'dragover', FILE)
    expect([event.defaultPrevented, data.dropEffect]).toEqual([true, 'copy'])
    expect(seen).toEqual([])
    expect(card.box.querySelector('[role=alert]')).toBeNull()
  })

  it('is not what a cell of a spreadsheet is: its text goes into the field, its picture nowhere', async () => {
    const card = await open(world())
    const seen = attaching(card.section)
    await act(async () => card.field().focus())
    await carry(card.field(), 'paste', ['text/plain', 'text/html', 'Files'], `${MARKER}\r\n`)
    expect(card.field().value).toBe(MARKER)
    expect(seen).toEqual([])
    expect(card.box.querySelector('[role=alert]')).toBeNull()
  })

  it('takes a cell where the caret stands, into the first empty field from beside it, and nothing from an empty one', async () => {
    const CELL = ['text/plain', 'text/html', 'Files']
    const card = await open(world())
    await card.type('ad')
    await act(async () => {
      card.field().focus()
      card.field().setSelectionRange(1, 1)
    })
    await carry(card.field(), 'paste', CELL, 'bc\r\n')
    expect(card.field().value).toBe('abcd')
    await carry(card.field(), 'paste', CELL, '\r\n')
    expect(card.field().value).toBe('abcd')
    await card.type('')
    await act(async () => card.field().blur())
    await carry(card.box.querySelector('pre') as Element, 'paste', CELL, MARKER)
    expect(card.field().value).toBe(MARKER)
    expect(card.box.querySelector('[role=alert]')).toBeNull()
  })

  it('is refused in words also where a field takes nothing now, and the words go with the next try', async () => {
    const at = world()
    const alerts = (card: Awaited<ReturnType<typeof open>>) =>
      [...card.box.querySelectorAll('[role=alert]')].map((each) => each.textContent)
    at.on['secrets::once::status'] = () => {
      throw new WireError('TIMEOUT')
    }
    const card = await open(at)
    await carry(card.box.querySelector('pre') as Element, 'drop', FILE)
    expect(alerts(card)).toEqual(['No answer from the secrets worker.', "A file can't go in here."])
    delete at.on['secrets::once::status']

    const other = await open(world())
    await carry(other.field(), 'drop', FILE)
    expect(alerts(other)).toEqual(["A file can't go in here. Open it and paste its text."])
    await other.type('v')
    expect(alerts(other)).toEqual([])
  })

  it('is refused in words while it saves', async () => {
    const at = world()
    let fail = (_: unknown) => {}
    at.on['secrets::once::set'] = () => new Promise((_, reject) => (fail = reject))
    const card = await open(at)
    await card.type('v')
    await card.press('Save')
    await carry(card.box.querySelector('pre') as Element, 'paste', FILE)
    expect(card.box.querySelector('[role=alert]')?.textContent).toBe("A file can't go in here.")
    await act(async () => fail(new WireError('ONCE_FULL')))
    expect(card.field().value).toBe('v')
  })

  it('stays out of the chat also while no form stands there, and only until the card is closed', async () => {
    const at = world()
    let hear = () => {}
    at.on['harness::ask::answer'] = (_, next) =>
      new Promise((resolve) => {
        hear = () => resolve(next())
      })
    const card = await open(at)
    const seen = attaching(card.section)
    await card.type(MARKER)
    await card.submit()
    await wait(0)
    const line = () => card.box.querySelector('[role=status]') as HTMLElement
    expect(card.text()).toBe('npm token · saved, telling the agent…')
    for (const type of ['drop', 'paste']) {
      expect((await carry(line(), type, FILE)).event.defaultPrevented).toBe(true)
    }
    expect(seen).toEqual([])
    expect(card.text()).toBe("npm token · saved, telling the agent… A file can't go in here.")
    await act(async () => hear())
    await wait(0)
    expect(card.text()).toBe('npm token · saved for this command, once')
    await carry(line(), 'drop', FILE)
    expect(seen).toEqual(['drop'])
  })

  it('goes on being attached anywhere else in the chat, and text still goes into the field', async () => {
    const card = await open(world())
    const seen = attaching(card.section)
    await carry(card.composer, 'drop', FILE)
    await carry(card.composer, 'paste', FILE)
    await carry(card.field(), 'paste', ['text/plain'], 'text')
    expect(seen).toEqual(['drop', 'paste', 'paste'])
    expect(card.box.querySelector('[role=alert]')).toBeNull()
  })
})

describe('time and connection', () => {
  it('draws the time again without drawing the card again', async () => {
    const card = await open(world())
    await card.type('v')
    const before = drawn.form
    await wait(9 * 60_000 + 5000)
    expect(card.text()).toContain('55 s left')
    expect(drawn.form).toBe(before)
  })

  it('is over when the computer wakes up past the time, and saves nothing', async () => {
    const at = world()
    const card = await open(at)
    await card.type(MARKER)
    // The clock went on, the timers did not.
    vi.setSystemTime(NOW + 11 * 60_000)
    await card.press('Save')
    expect(card.text()).toBe('npm token · not answered in time. What you typed was not saved.')
    expect(at.sent('secrets::once::set')).toEqual([])
  })

  it.each([
    ['ahead', 3 * 3_600_000],
    ['behind', -3 * 3_600_000],
  ])('does not go by a clock that is far %s', async (_, off) => {
    vi.setSystemTime(NOW + off)
    const at = world()
    const card = await open(at)
    expect(card.text()).toContain('10 min left')
    await wait(9 * 60_000)
    expect(card.text()).toContain('60 s left')
    await card.type('v')
    await card.press('Save')
    expect(card.text()).toBe('npm token · saved for this command, once')
  })

  it('cannot save while the connection is away, and keeps the text', async () => {
    const at = world()
    const card = await open(at)
    await card.type('v')
    await act(async () => at.connection.set('disconnected'))
    expect(card.text()).toContain('Not connected.')
    expect(card.button('Save')?.disabled).toBe(true)
    await card.submit()
    await act(async () => at.connection.set('connected'))
    expect(at.sent('secrets::once::set')).toEqual([])
    expect(card.button('Save')?.disabled).toBe(false)
    expect(card.field().value).toBe('v')
  })
})

describe('saving for one use', () => {
  it('gives the value to the store, tells the harness only that it is saved, and is one line', async () => {
    const at = world()
    const card = await open(at)
    await card.type(MARKER)
    await card.press('Save')
    expect(at.sent('secrets::once::set')).toEqual([
      {
        request_id: SECRET.request_id,
        reader: 'ide',
        expires_in_s: 3600,
        fields: [{ name: 'NPM_TOKEN', value: MARKER, for: { ...COMMAND, var: 'NPM_TOKEN' } }],
      },
    ])
    expect(at.sent('harness::ask::answer')).toEqual([
      { session_id: 's1', question_id: 'q1', turn_id: 't1', secret: { saved: true }, by: { channel: 'chat' } },
    ])
    expect(card.text()).toBe('npm token · saved for this command, once')
  })

  it('empties the field at once, and puts the text back with a reason that quotes nothing', async () => {
    const at = world()
    let fail = (_: unknown) => {}
    at.on['secrets::once::set'] = () => new Promise((_, reject) => (fail = reject))
    const card = await open(at)
    await card.type(MARKER)
    await card.press('Save')
    expect(card.field().value).toBe('')
    expect(card.text()).toContain('Saving…')
    await act(async () => fail(new WireError('ONCE_FULL')))
    expect(card.field().value).toBe(MARKER)
    expect(card.box.querySelector('[role=alert]')?.textContent).toBe(
      'Too many secrets are waiting to be used. Try again later.',
    )
    // An error nobody knows gets fixed words too.
    at.on['secrets::once::set'] = () => {
      throw new WireError('SOMETHING_NEW')
    }
    await card.press('Save')
    expect(card.box.querySelector('[role=alert]')?.textContent).toBe('It did not arrive. Try again.')
  })

  it('"Not now" tells the harness that the person declined, and nothing that was typed', async () => {
    const at = world()
    const card = await open(at)
    await card.type(MARKER)
    await card.press('Not now')
    expect(at.sent('harness::ask::answer')).toEqual([
      { session_id: 's1', question_id: 'q1', turn_id: 't1', dismissed: true, by: { channel: 'chat' } },
    ])
    expect(card.text()).toBe('npm token · declined')
  })

  it('says that it is saved while the harness cannot be told, and tells it again', async () => {
    const at = world()
    let down = true
    at.on['harness::ask::answer'] = (_, next) => {
      if (down) throw new WireError('TIMEOUT')
      return next()
    }
    const card = await open(at)
    await card.type('v')
    await card.press('Save')
    expect(card.text()).toBe('npm token · saved, telling the agent…')
    down = false
    await wait(2000)
    expect(card.text()).toBe('npm token · saved for this command, once')
    expect(at.sent('secrets::once::set')).toHaveLength(1)
  })

  it('tells the harness after a reload that came between saving and telling', async () => {
    const at = world()
    at.once.set(SECRET.request_id, {})
    const card = await open(at)
    expect(at.sent('harness::ask::answer')).toHaveLength(1)
    expect(card.text()).toBe('npm token · saved for this command, once')
  })

  it('after a lost reply asks whether it arrived, and goes on when it did', async () => {
    const at = world()
    at.on['secrets::once::set'] = (_, next) => {
      next()
      throw new WireError('TIMEOUT')
    }
    const card = await open(at)
    await card.type('v')
    await card.press('Save')
    expect(at.sent('secrets::once::set')).toHaveLength(1)
    expect(card.text()).toBe('npm token · saved for this command, once')
  })

  it('never sends the value again by itself, whatever the connection does', async () => {
    const at = world()
    const card = await open(at)
    await card.type(MARKER)
    let away = true
    at.on['secrets::once::set'] = () => {
      throw new WireError('TIMEOUT')
    }
    at.on['secrets::once::status'] = (_, next) => {
      if (away) throw new WireError('TIMEOUT')
      return next()
    }
    await card.press('Save')
    expect(card.text()).toContain('Not sure it arrived.')
    await act(async () => at.connection.set('disconnected'))
    await act(async () => at.connection.set('connected'))
    away = false
    await wait(3000)
    expect(card.text()).toContain('It did not arrive. Try again.')
    expect(card.field().value).toBe(MARKER)
    await wait(60_000)
    expect(at.sent('secrets::once::set')).toHaveLength(1)
  })

  it('stops asking once nobody looks at the card', async () => {
    const at = world()
    const card = await open(at)
    await card.type('v')
    at.on['secrets::once::set'] = () => {
      throw new WireError('TIMEOUT')
    }
    at.on['secrets::once::status'] = () => {
      throw new WireError('TIMEOUT')
    }
    await card.press('Save')
    await act(async () => card.root.render(null))
    const before = at.calls.length
    await wait(60_000)
    expect(at.calls.length).toBeLessThanOrEqual(before)
  })

  it('shows it as closed when the request was forgotten before the value came', async () => {
    const at = world()
    const card = await open(at)
    await card.type('v')
    at.forgotten.add(SECRET.request_id)
    await card.press('Save')
    expect(card.text()).toBe('npm token · closed. What you typed was not saved.')
    expect(at.sent('harness::ask::answer')).toEqual([])
  })
})

// Prevents: "was not saved" about a value that was.
it('never says that it was not saved when only the reply was lost', async () => {
  const at = world()
  const card = await open(at)
  await card.type(MARKER)
  at.on['secrets::once::set'] = (_, next) => {
    next()
    throw new WireError('TIMEOUT')
  }
  at.on['secrets::once::status'] = () => {
    throw new WireError('TIMEOUT')
  }
  await card.press('Save')
  delete at.on['secrets::once::status']
  // The card looks again by itself, before the save has asked.
  await act(async () => at.connection.set('reconnecting'))
  await act(async () => at.connection.set('connected'))
  await wait(20_000)
  expect(at.entry.state).toBe('answered')
  expect(card.text()).toBe('npm token · saved for this command, once')
})

it('does not say so either when the store stopped before it could answer', async () => {
  const at = world()
  const card = await open(at)
  await card.type(MARKER)
  at.on['secrets::once::set'] = (_, next) => {
    next()
    throw new WireError('invocation_stopped')
  }
  at.on['secrets::once::status'] = () => {
    throw new WireError('function_not_found')
  }
  await card.press('Save')
  expect(card.text()).toContain("The secrets worker isn't running")
  // It is back, and still has the value.
  delete at.on['secrets::once::status']
  await act(async () => void document.dispatchEvent(new Event('visibilitychange')))
  await wait(0)
  expect(card.text()).toBe('npm token · saved for this command, once')
})

it('does not say so when the value was taken back before anybody read it', async () => {
  const at = world()
  const card = await open(at)
  await card.type(MARKER)
  at.on['secrets::once::set'] = (_, next) => {
    next()
    at.forgotten.add(SECRET.request_id)
    throw new WireError('TIMEOUT')
  }
  await card.press('Save')
  expect(card.text()).toBe('npm token · closed')
})

it('still says it when another window answered and the store was slow to tell', async () => {
  const at = world()
  const card = await open(at)
  await card.type(MARKER)
  at.once.set(SECRET.request_id, {})
  at.on['secrets::once::status'] = () => {
    throw new WireError('TIMEOUT')
  }
  await card.press('Save')
  at.entry.state = 'answered'
  await at.announce()
  await wait(20_000)
  expect(card.text()).toBe('npm token · saved for this command, once. Already answered. What you typed was not saved.')
})

it('stays "not answered in time" when the save arrives after that', async () => {
  const at = world()
  const card = await open(at)
  await card.type(MARKER)
  let arrive = () => {}
  at.on['secrets::once::set'] = (_, next) => new Promise((done) => (arrive = () => done(next())))
  at.on['harness::ask::list'] = () => new Promise(() => {})
  at.on['harness::ask::answer'] = () => {
    throw new WireError('REFUSED')
  }
  await card.submit()
  await wait(10 * 60_000)
  // Whether it was saved, nobody knows yet, so the card doesn't say.
  expect(card.text()).toBe('npm token · not answered in time')
  await act(async () => arrive())
  await wait(0)
  expect(card.text()).toBe('npm token · not answered in time')
  expect(at.sent('harness::ask::answer')).toHaveLength(1)
})

it('does not claim an earlier try when another window may have saved', async () => {
  const at = world()
  const card = await open(at)
  await card.type(MARKER)
  at.on['secrets::once::set'] = () => {
    throw new WireError('TIMEOUT')
  }
  await card.press('Save')
  expect(card.text()).toContain('It did not arrive. Try again.')
  delete at.on['secrets::once::set']
  at.once.set(SECRET.request_id, {})
  await card.press('Save')
  expect(card.text()).toContain('from an earlier try or another window. That one counts, not this one.')
})

describe('two windows', () => {
  it('one answer counts, and the other window says that its text was not saved', async () => {
    const at = world()
    const [first, second] = [await open(at), await open(at)]
    await second.type(MARKER)
    expect(first.field().value).toBe('')
    await first.type('v')
    await first.press('Save')
    await at.announce()
    expect(second.text()).toBe(
      'npm token · saved for this command, once. Already answered. What you typed was not saved.',
    )
    expect(at.sent('secrets::once::set')).toHaveLength(1)
  })

  it('says so too when both save at the same moment', async () => {
    const at = world()
    const card = await open(at)
    await card.type('mine')
    at.once.set(SECRET.request_id, {})
    await card.press('Save')
    expect(card.text()).toContain('Already answered. What you typed was not saved.')
  })

  it('comes back empty after a reload', async () => {
    const at = world()
    const card = await open(at)
    await card.type(MARKER)
    await act(async () => card.root.unmount())
    roots = roots.filter((each) => each !== card.root)
    const again = await open(at)
    expect(again.field().value).toBe('')
    expect(again.field().type).toBe('password')
  })
})

describe('where the value must never be', () => {
  /** Everything the page can leave something in. */
  function traces() {
    const storage = [localStorage, sessionStorage].map((each) => JSON.stringify({ ...each }))
    const fields = [...document.querySelectorAll('input, textarea')].map((each) => (each as HTMLInputElement).value)
    return [
      document.documentElement.outerHTML,
      location.href,
      JSON.stringify(history.state),
      document.cookie,
      ...storage,
      ...fields,
    ].join('\n')
  }

  it('reaches the store and nothing else, through a failure, a lost reply, saving and closing', async () => {
    const logs = (['log', 'info', 'warn', 'error', 'debug'] as const).map((each) =>
      vi.spyOn(console, each).mockImplementation(() => {}),
    )
    const writeText = vi.fn()
    vi.stubGlobal('navigator', Object.assign(Object.create(navigator), { clipboard: { writeText } }))
    const execCommand = vi.fn()
    Object.assign(document, { execCommand })
    const at = world()
    const card = await open(at)

    // Filled and hidden: only the field itself holds it, not the page's markup.
    await card.type(MARKER)
    expect(document.documentElement.outerHTML).not.toContain(MARKER)
    await card.press('Show npm token')
    expect(document.documentElement.outerHTML).not.toContain(MARKER)
    await card.press('Show npm token')

    at.on['secrets::once::set'] = () => {
      throw new WireError('ONCE_FULL')
    }
    await card.press('Save')
    expect(document.documentElement.outerHTML).not.toContain(MARKER)

    at.on['secrets::once::set'] = () => {
      throw new WireError('TIMEOUT')
    }
    await card.press('Save')
    expect(card.field().value).toBe(MARKER)
    const old = card.field()

    delete at.on['secrets::once::set']
    await card.press('Save')
    expect(card.text()).toBe('npm token · saved for this command, once')
    // The field it was typed into is gone and empty, so there is nothing to undo.
    expect(old.isConnected).toBe(false)
    expect(old.value).toBe('')

    const closed = await open(world())
    await closed.type(MARKER)
    await closed.press('Not now')

    expect(traces()).not.toContain(MARKER)
    const elsewhere = at.calls.filter((each) => each.id !== 'secrets::once::set')
    expect(JSON.stringify(elsewhere)).not.toContain(MARKER)
    expect(at.sent('secrets::once::set')).toHaveLength(3)
    expect(JSON.stringify(logs.map((each) => each.mock.calls))).not.toContain(MARKER)
    expect(writeText).not.toHaveBeenCalled()
    expect(execCommand).not.toHaveBeenCalled()
  })
})

describe('a key the person kept out of the message', () => {
  /** The console's half: answers a card of this chat with what it holds. */
  function holds(card: { section: HTMLElement }, kept: Record<string, string>) {
    const heard: Payload[] = []
    card.section.addEventListener(SECRET_CARD_EVENT, (event) => {
      const { fill, ...detail } = (event as CustomEvent).detail
      heard.push(fill ? { ...detail, fill: typeof fill } : detail)
      fill?.(kept)
    })
    return heard
  }
  /** The card waits for its command until the chat listens. */
  async function openLate(at: World, kept: Record<string, string>) {
    let say = () => {}
    at.on['harness::ask::secret-card'] = (_, next) => new Promise((done) => (say = () => done(next())))
    const card = await open(at)
    const heard = holds(card, kept)
    await act(async () => say())
    await wait(0)
    return { card, heard }
  }

  it('is filled in, says so, and goes nowhere before Save', async () => {
    const at = world()
    const { card, heard } = await openLate(at, { NPM_TOKEN: MARKER })
    expect(card.field().value).toBe(MARKER)
    expect(card.field().type).toBe('password')
    expect(card.text()).toContain('Filled in with what you kept out of this chat. Only Save hands it over.')
    expect(at.sent('secrets::once::set')).toEqual([])
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields[0].value).toBe(MARKER)
    // The message box is tested against the same file.
    expect(heard).toEqual(AGREED.taken)
    expect([SECRET_CARD_EVENT, KEPT_KEYS_EVENT]).toEqual([AGREED.events.card, AGREED.events.kept])
  })

  it('fills hidden fields only, and nothing it was not asked for', async () => {
    const at = world({ label: 'Shop login', fields: LOGIN })
    const { card, heard } = await openLate(at, { SHOP_USER: 'sam', SHOP_PASSWORD: MARKER, ELSE: 'x' })
    expect(heard[0].names).toEqual(['SHOP_PASSWORD', 'SHOP_CODE'])
    expect(card.field('User name').value).toBe('')
    expect(card.field('Password').value).toBe(MARKER)
    expect(card.text()).toContain('Password: filled in with what you kept')
  })

  it('takes a key that is kept while it is already open', async () => {
    const at = world()
    const card = await open(at)
    holds(card, { NPM_TOKEN: MARKER })
    expect(card.field().value).toBe('')
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    expect(card.field().value).toBe(MARKER)
  })

  it('does not call it something the person typed', async () => {
    const at = world({ label: 'Shop login', fields: LOGIN })
    const kept: Record<string, string> = { SHOP_PASSWORD: MARKER }
    const { card } = await openLate(at, kept)
    kept.SHOP_CODE = KEY
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    expect(card.text()).toContain('Password, Backup code (optional): filled in')
    at.entry.state = 'expired'
    await at.announce()
    await wait(0)
    expect(card.text()).toBe('Shop login · not answered in time')
  })

  it('nor after a save that failed', async () => {
    const at = world()
    const card = await open(at)
    holds(card, { NPM_TOKEN: KEY })
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    at.on['secrets::once::set'] = () => {
      throw new WireError('ONCE_FULL')
    }
    await card.press('Save')
    expect(card.text()).toContain('Too many secrets')
    at.entry.state = 'answered'
    await at.announce()
    expect(card.text()).toBe('npm token · saved for this command, once')
  })

  it('takes a corrected value for what it was given, not for what the person typed', async () => {
    const kept: Record<string, string> = { NPM_TOKEN: 'mistyped' }
    const { card } = await openLate(world(), kept)
    const corrected = async (value: string) => {
      kept.NPM_TOKEN = value
      await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    }
    await corrected(MARKER)
    expect(card.field().value).toBe(MARKER)
    expect(card.text()).toContain('Filled in with what you kept')
    await card.type('mine')
    await corrected(KEY)
    expect(card.field().value).toBe('mine')
  })

  // Prevents: a program's output that picks which of the person's keys stands ready.
  it('is not filled in on a card for a command that failed, and the chat keeps it', async () => {
    const at = world({ for_call: 'call-1' })
    const card = await open(at)
    const asked = vi.fn((each: Event) => (each as CustomEvent).detail.fill?.({ NPM_TOKEN: KEY }))
    card.section.addEventListener(SECRET_CARD_EVENT, asked)
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    expect(card.field().value).toBe('')
    await card.type(MARKER)
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields[0].value).toBe(MARKER)
    expect(asked).not.toHaveBeenCalled()
  })

  it('leaves a field empty that the person emptied', async () => {
    const { card } = await openLate(world(), { NPM_TOKEN: MARKER })
    await card.type('')
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    expect(card.field().value).toBe('')
  })

  it('no longer says it is that key once the person changed it, and tells nobody about a "Not now"', async () => {
    const { card, heard } = await openLate(world(), { NPM_TOKEN: KEY })
    await card.type('mine')
    expect(card.text()).not.toContain('Filled in with')
    await card.press('Not now')
    expect(heard).toHaveLength(1)
  })
})

it('leaves a key pasted as text to the message box', async () => {
  const card = await open(world())
  const keys = { code: 'KeyV', key: 'V', shiftKey: true, ctrlKey: true, bubbles: true }
  await act(async () => void card.composer.dispatchEvent(new KeyboardEvent('keydown', keys)))
  const event = await paste(card.composer, KEY)
  expect(event.defaultPrevented).toBe(false)
  expect(card.field().value).toBe('')
  await act(async () => void card.composer.dispatchEvent(new KeyboardEvent('keydown', { ...keys, shiftKey: false })))
  await paste(card.composer, KEY)
  expect(card.field().value).toBe(KEY)
})

/** `{alnum:36}` and the like, made up. */
const MADE: Record<string, string> = {
  alnum: 'aB3dEF5gH7jK9mN1pQ2rS4tU6vW8xY0zAbCd',
  letters: 'aBdEFgHjKmNpQrStUvWxYzAbCdGhJkLnPqRs',
  digits: '1234567890',
  hex: '0123456789abcdef',
}
const made = (text: string) =>
  text.replace(/\{(\w+):(\d+)\}/g, (_, kind, count) => (MADE[kind] ?? '').repeat(16).slice(0, Number(count)))
it.each(AGREED.keys.map(([text, name]) => [made(text ?? ''), name]))('knows a key by its shape: %s', (text, name) => {
  expect(detectPastedSecret(text ?? '')?.name ?? null).toBe(name)
})

describe('a secret the person has saved', () => {
  const SAVED = {
    name: 'NPM_TOKEN',
    ref: 'secret://NPM_TOKEN',
    store: 'vault',
    consumers: ['github'],
    hint: `npm_${MARKER}`,
    fingerprint: MARKER,
  }
  const having = (secrets: Payload[], change: Payload = {}, reply: Payload = { once_from: true }) => {
    const at = world(change)
    at.on['secrets::list'] = () => ({ secrets, ...reply })
    return at
  }
  const USE = 'Use the saved NPM_TOKEN'
  const HANDS = 'This hands your saved NPM_TOKEN to the command above, once.'

  it('is offered by its name, takes two presses, and only its name is sent', async () => {
    const at = having([SAVED])
    const card = await open(at)
    expect(card.text()).toContain(`${USE} (encrypted in iii)`)
    expect(card.box.innerHTML).not.toContain(MARKER)
    expect(card.text()).not.toContain('This hands')
    expect(card.button('Save')?.disabled).toBe(true)

    await card.press(USE)
    expect(at.sent('secrets::once::set')).toEqual([])
    expect(card.box.querySelector('input, textarea')).toBeNull()
    const hands = [...card.box.querySelectorAll('p')].find((each) => each.textContent === HANDS) as HTMLElement
    expect(hands.nextElementSibling?.contains(card.button('Save') as Node)).toBe(true)
    expect(card.button('Save')?.getAttribute('aria-describedby')).toBe(hands.id)
    expect(document.activeElement).toBe(card.button('Type it instead'))

    await card.press('Save')
    expect(at.sent('secrets::once::set')).toMatchObject([
      {
        reader: 'ide',
        fields: [
          {
            name: 'NPM_TOKEN',
            from: { name: 'NPM_TOKEN', store: 'vault' },
            for: { ...COMMAND, var: 'NPM_TOKEN' },
          },
        ],
      },
    ])
    expect(at.sent('secrets::once::set')[0].fields[0]).not.toHaveProperty('value')
    expect(at.entry.state).toBe('answered')
  })

  it('can be typed instead, before Save', async () => {
    const at = having([SAVED])
    const card = await open(at)
    await card.press(USE)
    await card.press('Type it instead')
    expect(card.text()).not.toContain('This hands')
    expect(document.activeElement).toBe(card.field())
    await card.type(MARKER)
    expect(card.button(USE)).toBeUndefined()
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields[0]).toMatchObject({ value: MARKER })
    expect(at.sent('secrets::once::set')[0].fields[0]).not.toHaveProperty('from')
  })

  // Prevents: a script that prints a name and so picks which of the person's keys stands ready.
  it('is not offered on a card for a command that failed, and nothing kept is filled in there', async () => {
    const at = having([SAVED], { for_call: 'call-1' })
    const card = await open(at)
    expect(card.text()).toContain('A command says that it lacks a secret')
    expect(card.button(USE)).toBeUndefined()
    expect(at.sent('secrets::list')).toEqual([])
    const asked = vi.fn()
    card.section.addEventListener(SECRET_CARD_EVENT, asked)
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    expect(asked).not.toHaveBeenCalled()
    await card.type(MARKER)
    await card.press('Save')
    expect(at.entry.state).toBe('answered')
    expect(asked).not.toHaveBeenCalled()
  })

  it('is offered only if it is the person’s, set, and the store can hand it out', async () => {
    for (const at of [
      having([{ ...SAVED, name: 'OTHER_TOKEN' }]),
      having([{ ...SAVED, name: 'npm_token' }]),
      having([{ ...SAVED, created_by: 'github' }]),
      having([{ ...SAVED, store: 'env' }]),
      having([SAVED], {}, {}),
    ]) {
      const card = await open(at)
      expect(card.button(USE)).toBeUndefined()
      expect(card.field()).not.toBeNull()
    }
    const failing = world()
    failing.on['secrets::list'] = () => {
      throw new WireError('KEY_MISMATCH')
    }
    const card = await open(failing)
    expect(card.button(USE)).toBeUndefined()
    expect(card.text()).not.toContain(MARKER)
  })

  it('says where it is kept', async () => {
    const env = await open(having([{ ...SAVED, store: 'env', location: '/work/app/.env.staging' }]))
    expect(env.text()).toContain(`${USE} (in .env.staging)`)
    expect(env.text()).not.toContain('/work/app/.env')
    const variable = await open(having([{ ...SAVED, store: 'env', location: 'secrets worker environment' }]))
    expect(variable.text()).toContain(`${USE} (in the secrets worker's environment)`)
    const kept = await open(having([{ ...SAVED, backend: 'onepassword' }]))
    expect(kept.text()).toContain(`${USE} (in 1Password)`)
  })

  it('goes with what is typed beside it, and never into a field that is not hidden', async () => {
    const at = having(
      [
        { ...SAVED, name: 'SHOP_USER' },
        { ...SAVED, name: 'SHOP_PASSWORD' },
      ],
      { fields: LOGIN },
    )
    const card = await open(at)
    expect(card.button('Use the saved SHOP_USER')).toBeUndefined()
    await card.type('mira', 'User name')
    await card.press('Use the saved SHOP_PASSWORD')
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields).toMatchObject([
      { name: 'SHOP_USER', value: 'mira', open: true },
      { name: 'SHOP_PASSWORD', from: { name: 'SHOP_PASSWORD', store: 'vault' } },
    ])
  })

  it('stays chosen when it could not be saved, and says when it is gone', async () => {
    const at = having([SAVED])
    at.on['secrets::once::set'] = () => {
      throw new WireError('SECRET_NOT_FOUND')
    }
    const card = await open(at)
    await card.press(USE)
    await card.press('Save')
    expect(card.text()).toContain("A saved secret you chose isn't there any more. Type it instead.")
    expect(card.text()).toContain(HANDS)
    expect(at.entry.state).toBe('open')
    // Gone from the list too, so it isn't offered again.
    at.on['secrets::list'] = () => ({ secrets: [], once_from: true })
    await card.press('Save')
    await card.press('Type it instead')
    expect(card.button(USE)).toBeUndefined()
    expect(card.field()).not.toBeNull()
  })

  // Prevents: a key pasted or kept that takes the place of the chosen one unseen.
  it('is not replaced by a key that is pasted or kept meanwhile', async () => {
    const at = having([SAVED])
    const card = await open(at)
    await card.press(USE)
    const event = await paste(card.composer, KEY)
    expect(event.defaultPrevented).toBe(false)
    card.section.addEventListener(SECRET_CARD_EVENT, (each) =>
      (each as CustomEvent).detail.fill?.({ NPM_TOKEN: MARKER }),
    )
    await act(async () => void card.section.dispatchEvent(new CustomEvent(KEPT_KEYS_EVENT)))
    expect(card.text()).toContain(HANDS)
    expect(card.text()).not.toContain('kept out of this chat')
    // The chat forgets the key it kept only if that one went.
    const states: string[] = []
    card.section.addEventListener(SECRET_CARD_EVENT, (each) => states.push((each as CustomEvent).detail.state))
    await card.press('Save')
    expect(at.sent('secrets::once::set')[0].fields[0]).not.toHaveProperty('value')
    expect(states).toEqual([])
  })

  // Prevents: a click on the words that undoes the choice.
  it('stays chosen when the words above it are clicked', async () => {
    const card = await open(having([SAVED]))
    await card.press(USE)
    expect(card.box.querySelector('label')).toBeNull()
    const words = [...card.box.querySelectorAll('blockquote *')].find((each) => each.textContent === 'npm token')
    await act(async () => (words as HTMLElement).click())
    expect(card.text()).toContain(HANDS)
  })

  it('says that it was not handed over when another window answered first', async () => {
    const at = having([SAVED])
    const card = await open(at)
    await card.press(USE)
    at.once.set(SECRET.request_id, {})
    await card.press('Save')
    expect(card.text()).toContain('Already answered. Your saved secret was not handed over.')
    expect(card.text()).not.toContain('What you typed')

    const other = having([SAVED])
    const late = await open(other)
    await late.press(USE)
    other.entry.state = 'answered'
    await other.announce()
    expect(late.text()).toContain('Already answered. Your saved secret was not handed over.')
  })

  // Prevents: "was not handed over" about one that was.
  it('never says that it did not go when only the reply was lost', async () => {
    for (const choose of [true, false]) {
      const at = having([SAVED])
      const card = await open(at)
      if (choose) await card.press(USE)
      else await card.type(MARKER)
      at.on['secrets::once::set'] = (_input, next) => {
        next()
        throw new WireError('TIMEOUT')
      }
      at.on['secrets::once::status'] = () => {
        throw new WireError('TIMEOUT')
      }
      await card.press('Save')
      delete at.on['secrets::once::status']
      // The card looks again by itself, before the save has asked.
      await act(async () => at.connection.set('reconnecting'))
      await act(async () => at.connection.set('connected'))
      await wait(0)
      await wait(20_000)
      expect(at.entry.state).toBe('answered')
      expect(card.text()).toContain('saved for this command, once')
      expect(card.text()).not.toMatch(/was not (saved|handed over)/)
    }
  })

  it('is still offered after secrets was away for a moment', async () => {
    const at = having([SAVED])
    const card = await open(at)
    await card.press(USE)
    for (const id of ['secrets::once::set', 'secrets::list'])
      at.on[id] = () => {
        throw new WireError('KEY_UNAVAILABLE')
      }
    await card.press('Save')
    await card.press('Type it instead')
    expect(card.button(USE)).toBeDefined()
  })

  it('does not say what Save does while there is no Save', async () => {
    const at = having([SAVED])
    const card = await open(at)
    await card.press(USE)
    at.on['secrets::once::status'] = () => {
      throw new WireError('function_not_found')
    }
    await act(async () => void document.dispatchEvent(new Event('visibilitychange')))
    await wait(0)
    expect(card.button('Save')).toBeUndefined()
    expect(card.text()).not.toContain('This hands')
  })
})
