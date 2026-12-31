import type { Host } from '@iii-dev/console-ui'
import { isValidElement, type ReactElement, type ReactNode } from 'react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { CommitBox } from '../CommitBox'
import type { SourceControlState } from '../use-source-control'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))
// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  return Object.fromEntries(
    [
      ...['Button', 'Checkbox', 'IconButton', 'StatusDot', 'StatusPanel', 'WorkerConfigurationDialog'],
      ...['Tooltip', 'TooltipContent', 'TooltipTrigger', 'List', 'SearchField', 'Separator'],
      ...['Popover', 'PopoverContent', 'PopoverTrigger', 'DropdownMenu', 'DropdownMenuCheckboxItem'],
      ...['DropdownMenuContent', 'DropdownMenuGroup', 'DropdownMenuItem', 'DropdownMenuLabel'],
      ...['DropdownMenuSeparator', 'DropdownMenuTrigger'],
    ].map((name) => [name, none]),
  )
})
vi.mock('@iii-dev/console-ui/format', () => ({
  errorCode: (error: { code?: string }) => error.code,
  errorMessage: (error: { message: string }) => error.message,
}))
vi.mock('../TextDialog', () => ({ TextDialog: () => null }))
vi.mock('../git-log', () => ({
  gitRecentSubjects: async () => ['feat: x'],
  gitHeadMessage: async () => null,
  gitRecentMessages: async () => [],
}))
const describeChanges = vi.hoisted(() => vi.fn(async (..._: unknown[]) => 'DIFF'))
vi.mock('../describe-changes', () => ({ describeChanges }))
const scope = vi.hoisted(() => vi.fn())
vi.mock('../writing-scope', () => ({ writingScope: scope }))
vi.stubGlobal('navigator', { platform: 'MacIntel' })

type Props = Record<string, unknown> & { children?: ReactNode }

/** Every element of a rendered tree, props like `render` and `action` too. */
function elements(node: unknown): ReactElement<Props>[] {
  if (Array.isArray(node)) return node.flatMap(elements)
  if (!isValidElement<Props>(node)) return []
  const { children, render, action } = node.props
  return [node, ...[children, render, action].flatMap(elements)]
}

const textOf = (node: ReactNode): string =>
  Array.isArray(node)
    ? node.map(textOf).join('')
    : isValidElement<Props>(node)
      ? textOf(node.props.children)
      : typeof node === 'string'
        ? node
        : ''

/** The calls to the worker; `answer` settles the last one. */
let calls: Record<string, unknown>[]
/** The model set for commit messages. */
let model: string | null
let answer: { resolve(value: unknown): void; reject(error: unknown): void }
/** The router's answer about drafts; an older one has none. */
let kinds: () => Promise<unknown>
const focus = vi.fn()

const host = {
  chat: { composerModel: () => 'chat::model' },
  iii: {
    call: (id: string, payload: Record<string, unknown>) => {
      if (id === 'shell::scm::commit-message-config') {
        return Promise.resolve({ model, thinking: 'low', instructions: '' })
      }
      if (id === 'router::kinds') return kinds()
      calls.push(payload)
      return new Promise((resolve, reject) => {
        answer = { resolve, reject }
      })
    },
  },
} as unknown as Host

const scm = {
  branch: 'main',
  busy: false,
  included: [{ path: 'a.ts', status: 'modified' }],
  note: null,
} as unknown as SourceControlState

function open(memoryKey?: string, state = scm) {
  const box = mount(CommitBox, { host, root: '/repo', scm: state, memoryKey })
  const all = () => elements(box.result)
  const button = (label: string) =>
    all().find((element) => element.props.onClick !== undefined && textOf(element.props.children).trim() === label)
  const field = () => all().find((element) => element.type === 'textarea')!
  return {
    ...box,
    button,
    /** The quiet buttons, in their order. */
    links: () =>
      all()
        .filter((element) => element.props.className === 'shui-commit-link')
        .map((element) => textOf(element.props.children)),
    message: () => field().props.value,
    /** The line that names the model. */
    writer: () => textOf(all().find((element) => element.props.className === 'shui-commit-writer')),
    said: () => textOf(all().find((element) => element.props.role === 'status')!.props.children),
    type: (value: string) => (field().props.onChange as (event: unknown) => void)({ target: { value } }),
    async press(label: string) {
      const currentTarget = { form: { querySelector: () => ({ focus }) } }
      ;(button(label)!.props.onClick as (event: unknown) => void)({ currentTarget })
      await settled()
    },
    async write(message: string) {
      answer.resolve({ message, model: 'small::one' })
      await settled()
    },
  }
}

const settled = () => new Promise((resolve) => setTimeout(resolve))

beforeEach(() => {
  calls = []
  model = null
  kinds = async () => ({ kinds: [] })
  scope.mockReset().mockResolvedValue(['repo:ada/app'])
  focus.mockClear()
})

describe('a written commit message', () => {
  it('is not asked for when the settings that may count cannot be read', async () => {
    scope.mockRejectedValue(new Error("this folder's project can't be read"))
    const box = open()
    await box.press('Generate')
    expect(calls).toEqual([])
    expect(box.message()).toBe('')
    expect(box.button('Retry')).toBeDefined()
  })

  it('goes on without them when the router cannot draft, so that the chat writes', async () => {
    scope.mockRejectedValue(new Error("this folder's project can't be read"))
    kinds = () => Promise.reject({ code: 'function_not_found', message: 'gone' })
    const box = open()
    await box.press('Generate')
    expect(calls).toMatchObject([{ changes: 'DIFF', scope: undefined, fallback_model: 'chat::model' }])
  })

  it('stops when it cannot be said whether the router can draft', async () => {
    scope.mockRejectedValue(new Error("this folder's project can't be read"))
    kinds = () => Promise.reject({ code: 'timeout', message: 'slow' })
    const box = open()
    await box.press('Generate')
    expect(calls).toEqual([])
  })

  it('describes the ticked files by the shared rules, and names the model that got them', async () => {
    const box = open()
    await box.press('Generate')
    expect(describeChanges).toHaveBeenLastCalledWith(host, '/repo', scm.included)
    await box.write('Fix the login')
    expect(box.writer()).toBe('Written by small::one')
    box.type('Mine')
    expect(box.writer()).toBe('')
  })

  it('goes on without them when a model is set for it, asked at that moment', async () => {
    const box = open()
    await settled()
    scope.mockRejectedValue(new Error("this folder's project can't be read"))
    model = 'own::model'
    await box.press('Generate')
    expect(calls[0].scope).toBeUndefined()
    await box.write('feat: a')

    model = null
    await box.press('Try again')
    expect(calls).toHaveLength(1)
    expect(box.button('Retry')).toBeDefined()
  })

  it('names them even where a model is set, which may be taken back meanwhile', async () => {
    model = 'own::model'
    const box = open()
    await settled()
    await box.press('Generate')
    expect(calls[0].scope).toEqual(['repo:ada/app'])
  })

  it('offers Shorter and Try again, which send it back with the wish', async () => {
    const box = open()
    expect(box.links()).toEqual([])
    await box.press('Generate')
    expect(calls[0]).toEqual({
      changes: 'DIFF',
      recent_subjects: ['feat: x'],
      scope: ['repo:ada/app'],
      fallback_model: 'chat::model',
    })
    await box.write('feat: a long one')
    expect(box.links()).toEqual(['Shorter', 'Try again'])
    expect(box.said()).toBe('Message written')

    await box.press('Shorter')
    expect(calls[1]).toMatchObject({ previous: 'feat: a long one', change: 'shorter' })
    await box.write('feat: a')
    // In front, so that the two others stay where they are.
    expect(box.links()).toEqual(['Undo', 'Shorter', 'Try again'])

    await box.press('Try again')
    expect(calls[2]).toMatchObject({ previous: 'feat: a', change: 'again' })
  })

  it('keeps its buttons in place while the next one is written, without a second call', async () => {
    const box = open()
    await box.press('Generate')
    await box.write('feat: a')
    await box.press('Shorter')
    expect(box.links()).toEqual(['Shorter', 'Try again'])
    expect(box.button('Shorter')?.props['aria-disabled']).toBe(true)
    expect(box.button('Shorter')?.props.disabled).toBeUndefined()
    expect(box.said()).toBe('Writing a message')
    await box.press('Shorter')
    expect(calls).toHaveLength(2)
  })

  it('is undone step by step, back to what was typed', async () => {
    const box = open()
    box.type('my words')
    await box.press('Generate')
    await box.write('one')
    await box.press('Try again')
    await box.write('two')

    await box.press('Undo')
    expect(box.message()).toBe('one')
    expect(focus).not.toHaveBeenCalled()
    await box.press('Undo')
    expect(box.message()).toBe('my words')
    expect(box.links()).toEqual([])
    expect(box.said()).toBe('Your own text is back')
    // The button is gone, so the field takes the focus.
    expect(focus).toHaveBeenCalledOnce()
  })

  it('is the person’s own once edited, and their draft stays in reach', async () => {
    const box = open()
    box.type('my words')
    await box.press('Generate')
    await box.write('one')
    box.type('one, edited')
    expect(box.links()).toEqual(['Restore draft'])
    await box.press('Restore draft')
    expect(box.message()).toBe('my words')
    await box.press('Restore draft')
    expect(box.message()).toBe('one, edited')
  })

  it('keeps its versions while the box is away', async () => {
    const box = open('pane')
    box.type('my words')
    await box.press('Generate')
    await box.write('one')
    box.unmount()
    const again = open('pane')
    expect(again.message()).toBe('one')
    await again.press('Undo')
    expect(again.message()).toBe('my words')
  })

  it('waits in the box when the page was left while it was written', async () => {
    const box = open('left')
    box.type('my words')
    await box.press('Generate')
    box.unmount()
    await box.write('one')
    const again = open('left')
    expect(again.message()).toBe('one')
    await again.press('Undo')
    expect(again.message()).toBe('my words')
  })

  // Prevents: a late answer takes the place of what was typed since, or comes back
  // for changes that are committed by now.
  it.each(['typed since', ''])('is dropped when the box was opened again before it came: %j', async (since) => {
    const box = open(`again ${since}`)
    box.type('my words')
    await box.press('Generate')
    box.unmount()
    const again = open(`again ${since}`)
    again.type(since)
    await box.write('one')
    again.unmount()
    expect(open(`again ${since}`).message()).toBe(since)
  })

  it('is dropped when the branch changes while it is written', async () => {
    const state = { ...scm }
    const box = open(undefined, state)
    await box.press('Generate')
    state.branch = 'other'
    box.type('')
    box.type('for the other branch')
    await box.write('one')
    expect(box.message()).toBe('for the other branch')
    expect(box.said()).toBe('')
  })

  it('stays when the next one fails, and Retry asks for the same', async () => {
    const box = open()
    await box.press('Generate')
    await box.write('one')
    await box.press('Shorter')
    answer.reject({ code: 'ROUTER_FAILED', message: 'it took too long' })
    await settled()
    expect(box.message()).toBe('one')
    await box.press('Retry')
    expect(calls[2]).toMatchObject({ previous: 'one', change: 'shorter' })
  })
})
