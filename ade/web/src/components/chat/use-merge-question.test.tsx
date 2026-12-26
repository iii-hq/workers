// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it } from 'vitest'
import type { GhRunner } from '@/lib/chat-aside'
import { useMergeQuestion } from './use-merge-question'

let root: Root | undefined
afterEach(() => {
  act(() => root?.unmount())
  document.body.replaceChildren()
})

it('asks about one pull request at a time, whichever answer comes first', async () => {
  const waiting: (() => void)[] = []
  const gh: GhRunner = (args) =>
    new Promise((resolve) => {
      const number = Number(args[2])
      const pull = {
        number,
        title: `Change ${number}`,
        state: 'OPEN',
        headRefName: 'feature',
        headRefOid: `${number}`.repeat(10),
        baseRefName: 'main',
        mergeable: 'MERGEABLE',
        mergeStateStatus: 'CLEAN',
      }
      const stdout = JSON.stringify(args[1] === 'checks' ? [] : pull)
      waiting.push(() => resolve({ exitCode: 0, stdout, stderr: '' }))
    })
  let ask: ReturnType<typeof useMergeQuestion>['ask'] | undefined
  function Panel() {
    const merge = useMergeQuestion(
      () => 1,
      () => {},
      () => null,
    )
    ask = merge.ask
    return merge.dialog
  }
  const box = document.body.appendChild(document.createElement('div'))
  root = createRoot(box)
  act(() => root?.render(<Panel />))
  const pr = (number: number) => ({
    repo: 'o/r',
    number,
    url: `https://github.com/o/r/pull/${number}`,
  })
  // The one asked for last is answered first.
  const settle = () =>
    act(async () => {
      for (const answer of waiting.splice(0).reverse()) answer()
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
  const question = () =>
    document.querySelector('[role="alertdialog"]')?.textContent

  await act(async () => {
    void ask?.(gh, pr(9))
    void ask?.(gh, pr(8))
  })
  await settle()
  expect(question()).toContain('Change 9')
  await act(async () => void ask?.(gh, pr(8)))
  await settle()
  expect(question()).toContain('Change 9')
})
