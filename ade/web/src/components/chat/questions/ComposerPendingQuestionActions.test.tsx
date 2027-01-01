// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { PendingQuestionActions } from './ComposerPendingQuestionActions'

let root: Root
const onAdvance = vi.fn()
const show = (over: { disabled?: boolean; stopping?: boolean }) =>
  act(async () =>
    root.render(
      <PendingQuestionActions
        questionIndex={1}
        isLastQuestion
        canAdvance
        isComplete
        isResponding={false}
        disabled={false}
        stopping={false}
        onPrevious={() => {}}
        onAdvance={onAdvance}
        {...over}
      />,
    ),
  )
const submit = () =>
  document.querySelector<HTMLButtonElement>('[aria-label="Submit answers"]')
const click = () => act(async () => submit()?.click())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  onAdvance.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('ignores the clicks meant for Stop, which stood there a moment ago', async () => {
  await show({ stopping: true })
  await show({ stopping: false })
  await click()
  expect(onAdvance).not.toHaveBeenCalled()
  await act(async () => vi.advanceTimersByTime(500))
  await click()
  expect(onAdvance).toHaveBeenCalledTimes(1)
})

it('takes nothing while the chat is locked', async () => {
  await show({ disabled: true })
  expect(
    [...document.querySelectorAll('button')].map((each) => each.disabled),
  ).toEqual([true, true])
})
