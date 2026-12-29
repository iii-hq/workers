// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ComposerPendingUserInputPanel } from './ComposerPendingUserInputPanel'
import type { PendingUserInput } from './pending-user-inputs'
import type { PendingUserInputDraftAnswer } from './pendingUserInput'
import { togglePendingUserInputOptionSelection } from './pendingUserInput'

/** The cases of T3 Code's own tests of its panel, on iii's parts. */

const question = (id: number) => ({
  id: String(id),
  header: `Topic ${id + 1}`,
  question: `Choose for question ${id + 1}`,
  multiSelect: false,
  options: [
    {
      label: 'Incremental ',
      value: 'Incremental ',
      description: 'One module at a time',
    },
    {
      label: 'All at once',
      value: 'All at once',
      preview: 'See [the plan](https://a.example)',
    },
  ],
})
const prompt = (over: Partial<PendingUserInput> = {}): PendingUserInput => ({
  requestId: 'q1',
  dismissible: true,
  questions: [question(0), question(1)],
  notes: [],
  ...over,
})

let root: Root
let chat: HTMLElement
let index: number
let answers: Record<string, PendingUserInputDraftAnswer>
const onAdvance = vi.fn(() => {
  index += 1
  draw(shown)
})
const onDismiss = vi.fn()
let shown: PendingUserInput

const draw = (next: PendingUserInput, responding = false) => {
  shown = next
  root.render(
    <TooltipProvider>
      <ComposerPendingUserInputPanel
        pendingUserInputs={[next]}
        chatRef={{ current: chat }}
        respondingRequestIds={responding ? ['q1'] : []}
        answers={answers}
        questionIndex={index}
        onToggleOption={(id, label) => {
          const asked = next.questions[Number(id)]
          answers = {
            ...answers,
            [id]: togglePendingUserInputOptionSelection(
              asked,
              answers[id],
              label,
            ),
          }
          draw(next)
          return true
        }}
        onAdvance={onAdvance}
        onDismiss={onDismiss}
      />
    </TooltipProvider>,
  )
}
const show = (next: PendingUserInput, responding = false) =>
  act(async () => draw(next, responding))
const button = (name: string) =>
  [...chat.querySelectorAll('button')].find(
    (each) =>
      each.textContent?.startsWith(name) ||
      each.getAttribute('aria-label') === name,
  ) as HTMLButtonElement
const later = () => act(async () => vi.advanceTimersByTime(200))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  document.body.innerHTML =
    '<section data-chat-session-id="s"><div></div><footer><div contenteditable="true" tabindex="0"></div></footer></section>'
  chat = document.querySelector('section') as HTMLElement
  root = createRoot(chat.firstElementChild as HTMLElement)
  index = 0
  answers = {}
  onAdvance.mockClear()
  onDismiss.mockClear()
})
afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('goes on to the next options when the question itself was focused, to scroll it', async () => {
  await show(prompt())
  const area = chat.querySelector(
    '[data-slot="scroll-area-viewport"]',
  ) as HTMLElement
  expect(area.textContent).toContain('Choose for question 1')
  // The browser makes it a tab stop once it overflows; jsdom has no layout.
  area.tabIndex = 0
  area.focus()
  await key(area, { key: '1', code: 'Digit1', keyCode: 49 })
  await later()
  expect(chat.textContent).toContain('Choose for question 2')
  expect(document.activeElement).toBe(button('Incremental'))
})

it('keeps the keyboard on the options when a pick moves to the next question', async () => {
  await show(prompt())
  button('Incremental').focus()
  await act(async () => button('Incremental').click())
  expect(button('Incremental').getAttribute('aria-pressed')).toBe('true')
  expect(onAdvance).not.toHaveBeenCalled()
  await later()
  expect(chat.textContent).toContain('Choose for question 2')
  expect(document.activeElement).toBe(button('Incremental'))
})

it('does not move on once it is locked', async () => {
  await show(prompt())
  await act(async () => button('Incremental').click())
  await show(prompt(), true)
  await later()
  expect(onAdvance).not.toHaveBeenCalled()
  expect(button('Incremental').disabled).toBe(true)
  expect(button('Dismiss question').disabled).toBe(true)
})

it('shows a preview under its option, outside the button', async () => {
  await show(prompt())
  const link = chat.querySelector('a')
  expect(link?.textContent).toContain('the plan')
  expect(link?.closest('button')).toBeNull()
})

it('folds to one row, and opens by itself at the next question', async () => {
  await show(prompt())
  const row = chat.querySelector('[aria-expanded]') as HTMLElement
  await act(async () => row.click())
  await act(async () => vi.runAllTimers())
  expect(row.getAttribute('aria-expanded')).toBe('false')
  expect(row.textContent).toContain('Choose for question 1')
  index = 1
  await show(prompt())
  expect(row.getAttribute('aria-expanded')).toBe('true')
})

it('has an X only where the question can be dismissed', async () => {
  await show(prompt({ dismissible: false }))
  expect(button('Dismiss question')).toBeUndefined()
  await show(prompt())
  await act(async () => button('Dismiss question').click())
  expect(onDismiss).toHaveBeenCalledExactlyOnceWith('q1')
})

const key = (target: Element, init: KeyboardEventInit) =>
  act(async () => {
    target.dispatchEvent(
      new KeyboardEvent('keydown', {
        bubbles: true,
        cancelable: true,
        ...init,
      }),
    )
  })

it('says on the caps which keys pick, by where the focus is', async () => {
  vi.stubGlobal('navigator', { userAgent: 'Macintosh' })
  await show(prompt())
  const box = chat.querySelector<HTMLElement>('footer div') as HTMLElement
  const cap = () => chat.querySelector('kbd')?.textContent
  expect(cap()).toBeUndefined()
  await act(async () => box.focus())
  expect(cap()).toBe('⌥1')
  await key(box, { key: '1', code: 'Digit1' })
  expect(button('Incremental').getAttribute('aria-pressed')).toBe('false')
  await key(box, { key: '¡', code: 'Digit1', altKey: true })
  expect(button('Incremental').getAttribute('aria-pressed')).toBe('true')
  await act(async () => box.blur())
  expect(cap()).toBeUndefined()
  await act(async () => button('Incremental').focus())
  expect(cap()).toBe('1')
  await show(prompt(), true)
  expect(cap()).toBeUndefined()
})

it('picks with a digit while the focus is in the question', async () => {
  await show(prompt())
  button('Dismiss question').focus()
  await key(button('Dismiss question'), { key: '1', code: 'Digit1' })
  await later()
  expect(chat.textContent).toContain('Choose for question 2')
})

// Prevents: a message somebody begins as the question comes up answers it.
it.each([
  ['1', 'Digit1', 49],
  ['Enter', 'Enter', 13],
  [' ', 'Space', 32],
])(
  'leaves %j alone with the caret nowhere, or in the box',
  async (...typed) => {
    const [name, code, keyCode] = typed
    await show(prompt())
    const box = chat.querySelector<HTMLElement>('footer div') as HTMLElement
    for (const target of [document.body, box]) {
      target.focus()
      await key(target, { key: name, code, keyCode })
      await later()
    }
    expect(button('Incremental').getAttribute('aria-pressed')).toBe('false')
    expect(onAdvance).not.toHaveBeenCalled()
    expect(chat.textContent).toContain('Choose for question 1')
  },
)

it('shows the next question from its top', async () => {
  await show(prompt())
  const viewports = () => [
    ...chat.querySelectorAll<HTMLElement>('[data-slot="scroll-area-viewport"]'),
  ]
  const before = viewports()
  expect(before).toHaveLength(2)
  for (const viewport of before) viewport.scrollTop = 80
  index = 1
  await show(prompt())
  for (const viewport of viewports()) {
    expect(before).not.toContain(viewport)
    expect(viewport.scrollTop).toBe(0)
  }
})
