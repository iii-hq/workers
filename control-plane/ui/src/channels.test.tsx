// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ChannelRow, Federation } from './types'

const confirm = vi.hoisted(() => vi.fn())
vi.mock('@iii-dev/console-ui', () => {
  const button = ({ variant: _v, size: _s, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: string; size?: string }) => <button {...p} />
  const plain = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const input = ({ onChange, ...p }: { value: string; onChange: (next: string) => void }) => <input {...p} onChange={(e) => onChange(e.target.value)} />
  return {
    Badge: plain, Button: button, IconButton: button, Dialog: plain, DialogContent: plain, DialogDescription: plain, DialogTitle: plain, EmptyState: () => null, Input: input, Skeleton: () => null, Switch: () => null,
    StatusPanel: ({ headline, detail, action }: { headline: string; detail: string; action?: ReactNode }) => (
      <>
        <p role="alert">{`${headline}: ${detail}`}</p>
        {action}
      </>
    ),
    useConfirm: () => ({ confirm, dialog: null }),
  }
})
vi.mock('@iii-dev/console-ui/format', () => ({
  // As the console's: the code comes before the sentence.
  errorMessage: (e: { code?: string; message: string }) => (e.code ? `${e.code}: ${e.message}` : e.message),
  errorCode: (e: { code?: string }) => e.code,
}))
let rows: ChannelRow[] | null
let unread: string | null
const refresh = vi.fn()
vi.mock('./live', () => ({ useRead: () => ({ data: rows, loading: false, connected: true, error: unread, refresh }) }))
import { ChannelsPanel, ChatFromCloudPanel } from './channels'
import { ALSO_DECIDES } from './company'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const ask = (id: string, over = {}) => ({ id, who: 'Bob (@bob)', sender_id: `chat-${id}`, asked_at: Date.now() - 120_000, by: 'request', state: 'waiting', ...over })
const telegram = (over: Partial<ChannelRow> = {}): ChannelRow => ({ channel: 'telegram', label: 'Telegram', found: true, enabled: false, kinds: ['approval'], state: 'off', sends_to: { label: 'Ana (@ana)', since: 1 }, change_requests: [], ...over })

let root: Root
let box: HTMLElement
let sent: { fn: string; input: unknown }[]
let answer: () => Promise<unknown>
const told = vi.fn()
/** What the machine says of who receives when the person is asked to confirm. */
let fresh: ChannelRow[] | null
/** The machine cannot read them. */
let unlisted = false
const call = (fn: string, input: unknown) => {
  if (fn === 'control-plane::channels::list' && unlisted) return Promise.reject(Object.assign(new Error('could not be read'), { code: 'database_error' }))
  if (fn === 'control-plane::channels::list') return Promise.resolve({ channels: fresh ?? rows })
  sent.push({ fn, input })
  return answer()
}
const host = { iii: { call } } as unknown as Host
const show = () => act(async () => root.render(<ChannelsPanel host={host} onChannels={told} />))
const button = (name: string) => [...box.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent) === name)
const press = (name: string) => act(async () => button(name)?.click())

beforeEach(() => {
  sent = []
  unread = null
  fresh = null
  unlisted = false
  confirm.mockReset().mockResolvedValue(true)
  answer = async () => ({})
  told.mockClear()
  refresh.mockClear()
  box = document.createElement('div')
  document.body.append(box)
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  box.remove()
})

describe('who receives on a channel (D-81)', () => {
  it('says who receives, on or off, and shows who asks without opening the channel', async () => {
    rows = [telegram({ change_requests: [ask('r1')] })]
    await show()
    expect(box.textContent).toContain('Off · approvals · to Ana (@ana)')
    expect(box.textContent).toContain('Bob (@bob) wants to receive what needs you')
    expect(box.textContent).toContain('chat-r1')
    expect(box.textContent).toContain(`Telegram sends to Ana (@ana) until you accept. ${ALSO_DECIDES}`)
    await press('Accept Bob (@bob)')
    await press('Refuse Bob (@bob)')
    expect(sent).toEqual([
      { fn: 'control-plane::channels::accept', input: { request_id: 'r1' } },
      { fn: 'control-plane::channels::refuse', input: { request_id: 'r1' } },
    ])
    expect(refresh).toHaveBeenCalledTimes(2)
    expect(told).toHaveBeenCalledTimes(2)
  })

  it('asks before somebody else decides for the person, with who receives at that moment, and refuses at once', async () => {
    rows = [telegram({ change_requests: [ask('r1')] })]
    fresh = [telegram({ sends_to: { label: 'Kim (@kim)', since: 2 }, change_requests: [ask('r1')] })]
    confirm.mockResolvedValue(false)
    await show()
    await press('Accept Bob (@bob)')
    expect(confirm.mock.calls).toEqual([[{
      title: 'Send to Bob (@bob) instead of Kim (@kim)?',
      description: "Telegram stops sending to Kim (@kim), who can't answer any more. Bob (@bob), chat-r1, gets what waits for you, and can approve what your agents ask for.",
      confirmLabel: 'Accept',
    }]])
    expect(sent).toEqual([])
    expect(button('Accept Bob (@bob)')?.disabled).toBe(false)
    await press('Refuse Bob (@bob)')
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(sent).toEqual([{ fn: 'control-plane::channels::refuse', input: { request_id: 'r1' } }])
  })

  it('says why an answer did not go, in the words of the machine, and reads the channels again', async () => {
    rows = [telegram({ change_requests: [ask('r1')] })]
    answer = () => Promise.reject(new Error('This request is gone. See who receives now in Channels.'))
    await show()
    await press('Accept Bob (@bob)')
    expect(box.querySelector('[role=alert]')?.textContent).toBe("Couldn't change that: This request is gone. See who receives now in Channels.")
    expect(refresh).toHaveBeenCalled()
  })

  it('keeps a refused one inside the channel, still there to accept, and shows a crowd a few at a time', async () => {
    rows = [telegram({ change_requests: [...Array.from({ length: 5 }, (_, i) => ask(`w${i}`, { who: `Chat ${i}` })), ask('no', { who: 'Eve', state: 'refused' })] })]
    await show()
    expect(box.querySelectorAll('.cp-ch-ask')).toHaveLength(3)
    expect(box.textContent).not.toContain('Eve')
    await press('Show all 5')
    expect(box.querySelectorAll('.cp-ch-ask')).toHaveLength(5)
    await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
    expect(box.textContent).toContain('Eve was refused')
    expect(button('Accept Eve')).toBeDefined()
    expect(button('Refuse Eve')).toBeUndefined()
  })

  it('is changed by hand: what to do on the other side first, then the place, and says who receives now', async () => {
    rows = [telegram()]
    await show()
    await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
    await press('Change…')
    expect(box.textContent).toContain(`It sends to Ana (@ana) now. ${ALSO_DECIDES}`)
    expect(box.textContent).toContain('From the other chat, send /start to the bot. Then accept it here.')
    const write = async (text: string) => {
      const input = box.querySelector('input') as HTMLInputElement
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, text)
      await act(async () => input.dispatchEvent(new Event('input', { bubbles: true })))
      await act(async () => box.querySelector('form')?.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })))
    }
    answer = () => Promise.reject(new Error('Telegram knows no chat 12. Send /start from it first.'))
    await write('12')
    expect(box.querySelector('[role=alert]')?.textContent).toBe('Nothing changed: Telegram knows no chat 12. Send /start from it first.')
    answer = async () => ({ sends_to: { label: 'Bob (@bob)', since: 2 } })
    await write(' 7421003 ')
    expect(sent.at(-1)).toEqual({ fn: 'control-plane::channels::change', input: { channel: 'telegram', to: '7421003' } })
    expect(box.textContent).toContain('Telegram sends to Bob (@bob) now')
    expect(box.textContent).toContain("Ana (@ana) gets nothing more, and can't answer.")
    expect(told).toHaveBeenCalled()
  })

  it('stays disconnected until the person connects it, and says so when its worker did not answer', async () => {
    rows = [telegram({ state: 'not_linked', sends_to: null, awaits_connect: true })]
    answer = () => Promise.reject(new Error("Telegram's worker did not answer, so it stays disconnected. Try again in a minute."))
    await show()
    expect(box.textContent).toContain('You disconnected it. Nobody can connect it until you press Connect.')
    await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
    expect(box.textContent).toContain('Sends toDisconnected')
    expect(box.textContent).not.toContain('Send /start to the bot from the chat')
    expect(sent).toEqual([])
    await press('Connect…')
    expect(sent).toEqual([{ fn: 'control-plane::channels::connect', input: { channel: 'telegram' } }])
    expect(box.querySelector('[role=alert]')?.textContent).toContain('it stays disconnected')
    expect(box.textContent).not.toContain('Waiting for it…')
    answer = async () => ({ sends_to: null })
    await press('Retry')
    expect(sent).toHaveLength(2)
    expect(box.querySelector('[role=alert]')).toBeNull()
    expect(box.textContent).toContain('Waiting for it…')
    expect(refresh).toHaveBeenCalled()
  })

  it('offers only Connect on a channel the person disconnected, not a yes to who they had refused (D-81)', async () => {
    // The machine closed who waited; who was refused stays refused.
    const change_requests = [ask('b', { who: 'Eve (@eve)', state: 'refused' })] as never
    rows = [telegram({ state: 'not_linked', sends_to: null, awaits_connect: true, change_requests })]
    await show()
    await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
    expect(box.textContent).toContain('Nobody can connect it until you press Connect.')
    expect([...box.querySelectorAll('button')].map((b) => b.getAttribute('aria-label') ?? b.textContent).filter((n) => /Accept|Refuse|Change/.test(n ?? ''))).toEqual([])
    expect(button('Connect…')).toBeDefined()
    // Connect was pressed: who was refused can be accepted, as before.
    rows = [telegram({ state: 'not_linked', sends_to: null, awaits_connect: false, change_requests })]
    await show()
    expect(button('Accept Eve (@eve)')).toBeDefined()
  })

  it('says before a Disconnect that who asks has to ask again, and nothing of it when nobody does (D-81)', async () => {
    for (const [change_requests, says] of [[[ask('a')], true], [[], false], [[ask('a', { by: 'config' })], false]] as const) {
      rows = [telegram({ change_requests: change_requests as never })]
      await show()
      if (!button('Disconnect')) await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
      confirm.mockClear()
      await press('Disconnect')
      const { description } = confirm.mock.calls[0]?.[0] as { description: string }
      expect(description.includes('Who asks to receive has to ask again after that.')).toBe(says)
      expect(description).toContain('Nobody can connect it again until you press Connect.')
    }
  })

  it('changes nothing on a channel disconnected meanwhile, and says why (D-81)', async () => {
    rows = [telegram({ change_requests: [ask('a')] as never })]
    await show()
    const why = 'You disconnected Telegram, and that closed this request. After Connect, whoever wants to receive asks again.'
    answer = failing('not_found', why)
    fresh = [telegram({ state: 'not_linked', sends_to: null, awaits_connect: true, change_requests: [] })]
    await press('Accept Bob (@bob)')
    expect(box.querySelector('[role=alert]')?.textContent).toBe(`Couldn't change that: ${why}`)
    expect(button('Retry')).toBeUndefined()
  })

  const failing = (code: string, message: string) => () => Promise.reject(Object.assign(new Error(message), { code }))
  const UNSURE = 'Could not check who is asking, so nothing changed. Try again in a minute.'

  it('asks the same again when the machine could not tell who asked, without asking to confirm again', async () => {
    rows = [telegram({ change_requests: [ask('a')] })]
    await show()
    await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
    for (const [name, fn, input] of [
      ['Disconnect', 'control-plane::channels::unpair', { channel: 'telegram' }],
      ['Accept Bob (@bob)', 'control-plane::channels::accept', { request_id: 'a' }],
      ['Refuse Bob (@bob)', 'control-plane::channels::refuse', { request_id: 'a' }],
    ] as const) {
      sent = []
      confirm.mockClear()
      answer = failing('caller_unknown', UNSURE)
      await press(name)
      expect(box.querySelector('[role=alert]')?.textContent).toBe(`Couldn't change that: ${UNSURE}`)
      answer = async () => ({})
      await press('Retry')
      expect(sent).toEqual([{ fn, input }, { fn, input }])
      expect(confirm).toHaveBeenCalledTimes(name.startsWith('Refuse') ? 0 : 1)
      expect(box.querySelector('[role=alert]')).toBeNull()
    }
    answer = failing('database_error', 'Conversion error from type Text at index: 0')
    await press('Accept Bob (@bob)')
    expect(box.querySelector('[role=alert]')?.textContent).toBe("Couldn't change that: This machine couldn't read or save what it keeps. Try again in a minute.")
    // What would get the same answer has nothing to try again.
    answer = failing('not_found', 'That request is gone.')
    await press('Accept Bob (@bob)')
    expect(box.querySelector('[role=alert]')?.textContent).toContain('That request is gone.')
    expect(button('Retry')).toBeUndefined()
  })

  it('says who is refused why, with nothing to try again (D-81)', async () => {
    const ONLY_YOU = 'Only you change where a channel sends, in the Console on this machine; neither an agent, nor a channel, nor iii cloud can.'
    rows = [telegram({ change_requests: [ask('a')] as never })]
    await show()
    await act(async () => box.querySelector<HTMLButtonElement>('.cp-ch-main[aria-expanded=false]')?.click())
    answer = failing('forbidden', ONLY_YOU)
    for (const name of ['Accept Bob (@bob)', 'Refuse Bob (@bob)', 'Disconnect']) {
      await press(name)
      expect(box.querySelector('[role=alert]')?.textContent, name).toBe(`Couldn't change that: ${ONLY_YOU}`)
      expect(button('Retry'), name).toBeUndefined()
    }
    rows = [telegram({ state: 'not_linked', sends_to: null, awaits_connect: true })]
    await show()
    await press('Connect…')
    expect([...box.querySelectorAll('[role=alert]')].at(-1)?.textContent).toBe(`Couldn't connect Telegram: ${ONLY_YOU}`)
    expect(button('Retry')).toBeUndefined()
    expect(box.textContent).not.toContain('Waiting for it…')
  })

  it('while it waits for the message, a read that fails is not said as still waiting (D-81)', async () => {
    vi.useFakeTimers()
    try {
      rows = [telegram({ state: 'not_linked', sends_to: null, awaits_connect: true })]
      answer = async () => ({ sends_to: null })
      await show()
      await press('Connect…')
      expect(box.textContent).toContain('Waiting for it…')
      unlisted = true
      await act(async () => vi.advanceTimersByTimeAsync(10_000))
      expect(box.textContent).toContain("Couldn't check. Checking again…")
      expect(box.textContent).not.toContain('Waiting for it…')
      unlisted = false
      fresh = [telegram()]
      await act(async () => vi.advanceTimersByTimeAsync(10_000))
      expect(box.textContent).toContain('It sends to Ana (@ana).')
    } finally {
      vi.useRealTimers()
    }
  })

  it('says it could not read the channels, never that there are none, and that the ones it shows are from before', async () => {
    rows = null
    unread = 'What this machine keeps could not be read.'
    await show()
    expect(box.querySelector('[role=alert]')?.textContent).toContain(unread)
    expect(box.querySelector('.cp-ch-row')).toBeNull()
    await press('Retry')
    expect(refresh).toHaveBeenCalledTimes(1)
    rows = [telegram()]
    await show()
    expect(box.querySelector('[role=alert]')?.textContent).toContain('This is what they were before.')
    expect(box.textContent).toContain('to Ana (@ana)')
  })

  it('allows a blocked browser again with Retry', async () => {
    const apply = vi.fn().mockResolvedValueOnce(UNSURE).mockResolvedValue(null)
    const f = { chat: true, chat_keys: [{ id: 'k1', label: 'Browser name', fingerprint: '0123456789abcdef', blocked_at: 1, created_at: 1 }] } as unknown as Federation
    await act(async () => root.render(<ChatFromCloudPanel federation={f} apply={apply} />))
    await press('Allow Browser name')
    expect(box.querySelector('[role=alert]')?.textContent).toContain(UNSURE)
    await press('Retry')
    expect(apply.mock.calls).toEqual([[{ chat_key: { id: 'k1', blocked: false } }], [{ chat_key: { id: 'k1', blocked: false } }]])
    expect(box.querySelector('[role=alert]')).toBeNull()
  })
})
