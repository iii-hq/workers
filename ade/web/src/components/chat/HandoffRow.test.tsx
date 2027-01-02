// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { harnessEntry, parseHarnessCatalog } from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import { entrySegments } from '@/lib/sessions/entry-mapper'
import { PendingHandoffRow, type PendingHandoffRowProps } from './HandoffRow'
import { Message } from './Message'

vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: vi.fn(),
}))

const call = vi.fn()
let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  call.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const done = {
  message: 'Handed over from Codex to OpenCode.',
  from: 'acp-codex',
  to: 'acp-opencode',
  now: 'acp-opencode',
  state: 'done',
  old_agent: {
    name: 'Codex',
    model: { id: 'gpt-6-astra', name: 'GPT-6 Astra' },
    account: 'Work',
  },
  new_agent: {
    name: 'OpenCode',
    model: { id: 'opencode/big-pickle', name: 'Big Pickle' },
  },
  earlier: { messages: 42, calls: 1, left_out: 6, before_entry_id: 'e_1f' },
}

/** One entry as the transcript brings it, drawn as the chat draws it. */
async function show(
  details: Record<string, unknown>,
  { type = 'harness_switch', sessionId = 's-1' as string | undefined } = {},
) {
  const [message] = entrySegments({
    entry_id: 'e_switch_1',
    message: {
      role: 'custom',
      custom_type: type,
      content: [],
      details,
      timestamp: 1,
    },
  })
  await act(async () =>
    root.render(<Message message={message} sessionId={sessionId} />),
  )
  await act(async () => vi.dynamicImportSettled())
}

describe('a handover that counts with the next message', () => {
  const catalog = parseHarnessCatalog({
    harnesses: [
      { id: 'iii', name: 'iii' },
      { id: 'acp-codex', name: 'Codex' },
      { id: 'acp-claude', name: 'Claude Code' },
    ],
  })
  const pending = (props: Partial<PendingHandoffRowProps> = {}) =>
    act(async () =>
      root.render(
        <PendingHandoffRow
          source={harnessEntry(catalog, 'acp-codex')}
          target={harnessEntry(catalog, 'acp-claude')}
          oldAgent={{ model: 'GPT-6 Astra' }}
          newAgent={{ modelId: 'claude-opus-5-6' }}
          {...props}
        />,
      ),
    )
  const note = () => container.querySelector('p')?.textContent

  it('names both agents with their models, as a line that makes sense alone', async () => {
    await pending()
    const group = container.querySelector('[role="group"]')
    const name = document.getElementById(
      group?.getAttribute('aria-labelledby') ?? '',
    )
    expect(name?.textContent).toBe(
      'Handover pending from Codex · GPT-6 Astra to Claude Code · Opus 5.6',
    )
    expect(container.querySelectorAll('svg, img').length).toBeGreaterThan(2)
    // Nothing to open: what it says is there to read.
    expect(container.querySelector('[aria-expanded]')).toBeNull()
  })

  it('says how much goes to whom, without a number when it is not known', async () => {
    await pending({
      earlier: { messages: 42, calls: 1, leftOut: 3 },
      company: 'Anthropic',
    })
    expect(note()).toContain(
      'Claude Code (Anthropic) gets 42 messages and 1 call from this chat with your next message. 3 items are left out for size.',
    )
    await pending({ earlier: { messages: 1, calls: 0, leftOut: 0 } })
    expect(note()).toContain('Claude Code gets 1 message from this chat')
    await pending()
    expect(note()).toContain(
      'Claude Code gets the messages from this chat with your next message.',
    )
  })

  it('says what ends with the old agent', async () => {
    await pending()
    expect(note()).toContain(
      'Codex’s memory of this chat ends, and so does what you always allowed in it. A command it left running may go on.',
    )
    const source = harnessEntry(catalog, 'iii')
    await pending({
      source,
      oldAgent: { profile: 'Reviewer' },
      leftBehind: ['profile', 'skills'],
    })
    expect(note()).toContain(
      'The profile Reviewer, the skills and any hooks of this chat stay with iii, and what you always allowed in this chat ends.',
    )
    await pending({ source })
    expect(note()).toContain('Any hooks of this chat stay with iii, and')
  })

  it('says what changes about what is asked', async () => {
    const permissions = 'Claude Code does not follow Manual.'
    await pending({ source: harnessEntry(catalog, 'iii'), permissions })
    expect(note()).toContain(permissions)
    expect(button('Agree')).toBeUndefined()
  })

  describe('that needs a yes', () => {
    const question = 'Claude Code does not follow Manual. It may ask less.'
    const needed = {
      id: 'yes_1',
      sentence: question,
      mode: 'manual',
      valid_for_ms: 60000,
    }
    const ask = (props: Partial<PendingHandoffRowProps> = {}) =>
      pending({
        source: harnessEntry(catalog, 'iii'),
        permissions: question,
        question: needed,
        ...props,
      })
    beforeEach(() => void vi.useFakeTimers())
    afterEach(() => vi.useRealTimers())

    it('has the question once, and a button that is described by it', async () => {
      const onAgree = vi.fn()
      await ask({ onAgree })
      expect(note()?.split('does not follow Manual')).toHaveLength(2)
      const agree = button('Agree')
      const by = agree?.getAttribute('aria-describedby') ?? ''
      expect(document.getElementById(by)?.textContent).toBe(question)
      vi.advanceTimersByTime(700)
      await press(agree)
      expect(onAgree).toHaveBeenCalledOnce()
      // The way to stay keeps its place.
      expect(
        [...container.querySelectorAll('button')].map((b) => b.textContent),
      ).toEqual(['Stay with iii', 'Agree'])
      await ask()
      expect(button('Agree')?.disabled).toBe(true)
    })

    it.each([
      { mode: undefined },
      { valid_for_ms: undefined },
      { valid_for_ms: 0 },
      { valid_for_ms: 86_400_001 },
      { mode: 'unknown' },
    ])('shows only the question with %j', async (partial) => {
      await ask({ onAgree: vi.fn(), question: { ...needed, ...partial } })
      expect(note()).toContain(question)
      expect(button('Agree')).toBeUndefined()
      expect(button('Stay with iii')).toBeDefined()
    })

    it('starts over when the mode changes the id but the words stay the same', async () => {
      const onAgree = vi.fn()
      await ask({ onAgree })
      vi.advanceTimersByTime(700)
      await ask({ onAgree, question: { ...needed, id: 'yes_2' } })
      await press(button('Agree'))
      expect(onAgree).not.toHaveBeenCalled()
      vi.advanceTimersByTime(700)
      await press(button('Agree'))
      expect(onAgree).toHaveBeenCalledOnce()
    })

    it('takes no click that was meant for what was there before', async () => {
      const onAgree = vi.fn()
      await ask({ onAgree })
      const click = () =>
        act(async () =>
          button('Agree')?.dispatchEvent(
            new MouseEvent('click', { bubbles: true, detail: 1 }),
          ),
        )
      await click()
      expect(onAgree).not.toHaveBeenCalled()
      vi.advanceTimersByTime(700)
      await ask({
        onAgree,
        question: { ...needed, sentence: 'It asks nothing.' },
      })
      await click()
      expect(onAgree).not.toHaveBeenCalled()
      vi.advanceTimersByTime(700)
      await click()
      expect(onAgree).toHaveBeenCalledOnce()
    })
  })

  it('takes the pick back with one button', async () => {
    const onStay = vi.fn()
    await pending({ onStay })
    await press(button('Stay with Codex'))
    expect(onStay).toHaveBeenCalledOnce()
    await pending()
    expect(button('Stay with Codex')?.disabled).toBe(true)
  })
})

const line = () => {
  const found = container.querySelector<HTMLButtonElement>(
    '[data-handover] button[aria-controls]',
  )
  if (!found) throw new Error('no handover line')
  return found
}
const button = (label: string) =>
  [...container.querySelectorAll('button')].find((b) => b.textContent === label)
const press = (target?: HTMLElement) => act(async () => target?.click())

const text = () => container.textContent?.replace(/\s+/g, ' ') ?? ''

describe('the line of a handover', () => {
  it('names both agents with model and account, on a button that opens', async () => {
    await show(done)
    expect(line().textContent?.replace(/\s+/g, ' ').trim()).toBe(
      'Handed over from Codex · GPT-6 Astra · account Work to OpenCode · Big Pickle',
    )
    expect(line().querySelectorAll('[data-logo]')).toHaveLength(2)
    expect(container.querySelector('[data-harness-switch]')).toBeNull()
    expect(line().getAttribute('aria-expanded')).toBe('false')
    expect(text()).not.toContain('42 messages')

    await press(line())
    expect(line().getAttribute('aria-expanded')).toBe('true')
    const details = document.getElementById(
      line().getAttribute('aria-controls') ?? '',
    )
    expect(details?.hidden).toBe(false)
    expect(details?.textContent).toContain('OpenCode got42 messages and 1 call')
    expect(details?.textContent).toContain('Left out for size6 items')
  })

  it('stays open while it goes from handing over to done', async () => {
    await show({ ...done, state: 'handing_over', earlier: undefined })
    expect(line().textContent).toContain('Handing over')
    expect(container.querySelector('[aria-busy], .animate-spin')).toBeNull()
    await press(line())
    expect(text()).toContain('Done once OpenCode has read the earlier messages')
    await show(done)
    expect(line().textContent).toContain('Handed over')
    expect(text()).toContain('42 messages')
    expect(text()).not.toContain('Done once')
  })

  it('says why it failed and who got the chat, without opening', async () => {
    await show({
      ...done,
      state: 'failed',
      earlier: undefined,
      reason: 'OpenCode is signed out',
      message: 'It gets the earlier messages with the next message.',
    })
    expect(line().textContent).toContain('Handover failed')
    expect(text()).toContain(
      'OpenCode is signed out. The chat went to OpenCode.',
    )
    await press(line())
    expect(text()).toContain('It gets the earlier messages with the next')
  })

  it('says that the chat stayed, or that nobody knows', async () => {
    const failed = { ...done, state: 'failed', reason: 'It did not let go.' }
    const type = 'harness_switch_failed'
    await show({ ...failed, now: 'acp-codex' }, { type })
    expect(text()).toContain('It did not let go. The chat stayed with Codex.')
    await show({ ...failed, now: undefined }, { type })
    expect(text()).toContain(
      'It is not known whether the chat is with Codex or OpenCode',
    )
  })

  it('lists what stayed with iii and that approvals ended', async () => {
    await show({
      ...done,
      from: 'iii',
      old_agent: { name: 'iii', profile: 'Reviewer' },
      left_behind: ['profile', 'skills'],
      approvals_ended: true,
    })
    await press(line())
    expect(text()).toContain('Stayed with iiithe profile Reviewer, the skills')
    expect(text()).toContain('always allowed in this chat has ended')
  })

  it('shows what did not come back to iii and the change to Manual', async () => {
    const permissions =
      'This chat goes to Manual, because Codex asked for more than Auto.'
    await show({
      ...done,
      to: 'iii',
      now: 'iii',
      new_agent: { name: 'iii' },
      not_brought_back: {
        kinds: ['profile', 'skills', 'other'],
        profile: 'Reviewer',
      },
      permissions,
    })
    await press(line())
    expect(text()).toContain(
      'Not restored in iiithe profile Reviewer, the skills',
    )
    expect(text()).not.toContain('other')
    expect(text()).toContain(permissions)
  })

  it('names a model by its id when nobody sent a name', async () => {
    for (const [id, name] of [
      ['claude-opus-5-6', 'Opus 5.6'],
      ['claude-sonnet-4-5-20250929', 'Sonnet 4.5'],
      ['gpt-6-astra', 'GPT-6 Astra'],
      ['opencode/big-pickle', 'Big Pickle'],
    ]) {
      await show({ ...done, new_agent: { name: 'OpenCode', model: { id } } })
      expect(line().textContent).toContain(`OpenCode · ${name}`)
    }
  })

  it('says "got" only once the agent has read it', async () => {
    const { message: _, ...rest } = done
    for (const state of ['handing_over', 'failed']) {
      await act(async () => root.render(null))
      await show({ ...rest, state })
      await press(line())
      expect(text()).toContain('Given to OpenCode42 messages')
      expect(text()).not.toContain('OpenCode got')
      expect(text()).not.toContain('with a message from you')
    }
  })

  it('leaves it to the harness to say that nothing came before', async () => {
    const message = 'Handed over. There was nothing earlier to hand over.'
    const earlier = { messages: 0, calls: 0, left_out: 0, before_entry_id: 'e' }
    await show({ ...done, message, earlier })
    await press(line())
    expect(text()).toContain(message)
    expect(text()).not.toContain('0 messages')
    expect(button('Show the text')).toBeUndefined()
  })

  it('shows a plain switch for an old, copied or unknown entry', async () => {
    const { from, to } = done
    for (const more of [
      {},
      { message: 'The chat went from Codex to OpenCode.' },
      { state: 'pondering' },
    ]) {
      await show({ from, to, ...more })
      expect(container.querySelector('[data-handover]')).toBeNull()
      const switchLine = container.querySelector('[data-harness-switch]')
      expect(switchLine?.getAttribute('aria-label')).toBe(
        'Switched from Codex to OpenCode',
      )
      expect(switchLine?.querySelectorAll('[data-logo]')).toHaveLength(2)
    }
  })
})

describe('the text the new agent got', () => {
  it('is read only when asked for', async () => {
    call.mockResolvedValue({
      text: 'Person: fix it',
      messages: 42,
      calls: 1,
      omitted: { count: 6 },
    })
    await show(done)
    await press(line())
    expect(call).not.toHaveBeenCalled()
    await press(button('Show the text'))
    expect(call).toHaveBeenCalledWith('harness::handoff::render', {
      session_id: 's-1',
      before_entry_id: 'e_1f',
    })
    expect(container.querySelector('[data-handover-text]')?.textContent).toBe(
      'Person: fix it',
    )
    expect(text()).not.toContain('Put together again')
    await press(button('Hide the text'))
    expect(container.querySelector('[data-handover-text]')).toBeNull()
  })

  it('says when it is another cut than the agent got', async () => {
    call.mockResolvedValue({ text: 'x', messages: 2, calls: 0, omitted: null })
    await show(done)
    await press(line())
    await press(button('Show the text'))
    expect(text()).toContain(
      'not the same as what OpenCode was given: 2 messages and 0 calls, 0 items left out.',
    )
  })

  it('says nothing of the cut when the harness doesn’t', async () => {
    call.mockResolvedValue({ text: 'Person: fix it', omitted: null })
    await show(done)
    await press(line())
    await press(button('Show the text'))
    expect(text()).toContain('Person: fix it')
    expect(text()).not.toContain('Put together again')
  })

  it('says why it could not be read, and can be asked again', async () => {
    call.mockRejectedValueOnce(new Error('no such entry'))
    await show(done)
    await press(line())
    await press(button('Show the text'))
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      'no such entry',
    )
    call.mockResolvedValue(null)
    await press(button('Try again'))
    expect(text()).toContain('There is no text to show.')
  })

  it('is not offered without an entry to read before, or a chat', async () => {
    await show({ ...done, earlier: { ...done.earlier, before_entry_id: '' } })
    await press(line())
    expect(text()).toContain('42 messages')
    expect(button('Show the text')).toBeUndefined()
    await act(async () => root.render(null))
    await show(done, { sessionId: '' })
    await press(line())
    expect(button('Show the text')).toBeUndefined()
  })
})
