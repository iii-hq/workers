import {
  type Ref,
  type RefObject,
  useCallback,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
} from 'react'
import { type FlatTimelineRow, topLevelRowKey } from './transcript-window'

/** Move the focus to the next (1) or previous (-1) message. */
export type StepToMessage = (delta: 1 | -1) => void

const ROW = '[data-message-row]'
const rowIndex = (node: HTMLElement) =>
  Number(node.closest<HTMLElement>('[data-index]')?.dataset.index)

/** Where to start with nothing focused: the message in view, not the first one
 *  that happens to be mounted. */
function firstStep(
  container: HTMLElement,
  nodes: HTMLElement[],
  delta: 1 | -1,
) {
  const view = container.getBoundingClientRect()
  const inView = nodes.filter((node) => {
    const rect = node.getBoundingClientRect()
    return rect.bottom > view.top && rect.top < view.bottom
  })
  return (inView.length > 0 ? inView : nodes).at(delta === 1 ? 0 : -1)
}

/**
 * Next and previous message by key, through every row of the chat. Only the
 * rows around the view are mounted: a step to one that isn't mounts it first
 * and goes there in the commit that brings it. The calls of a batch are steps
 * of their own.
 */
export function useMessageSteps({
  stepRef,
  containerRef,
  contentRef,
  flatRows,
  mountRow,
  onStep,
}: {
  stepRef: Ref<StepToMessage> | undefined
  containerRef: RefObject<HTMLElement | null>
  contentRef: RefObject<HTMLDivElement | null>
  flatRows: readonly FlatTimelineRow[]
  /** Keeps this row mounted, and lets go of the one before. Pinning each for
   *  good, as a click does, would leave a whole chat mounted behind the keys. */
  mountRow: (key: string) => void
  onStep: (delta: 1 | -1) => void
}) {
  const waitingRef = useRef<{ key: string; delta: 1 | -1 } | null>(null)
  const go = useCallback(
    (node: HTMLElement, delta: 1 | -1) => {
      onStep(delta)
      const key = topLevelRowKey(node)
      if (key) mountRow(key)
      node.tabIndex = -1
      node.focus({ preventScroll: true })
      node.scrollIntoView({ block: 'nearest' })
      // Once more when the rows around it are drawn and measured.
      requestAnimationFrame(() => {
        if (node === document.activeElement) {
          node.scrollIntoView({ block: 'nearest' })
        }
      })
    },
    [mountRow, onStep],
  )
  useLayoutEffect(() => {
    const waiting = waitingRef.current
    if (!waiting) return
    const row = Array.from(contentRef.current?.children ?? []).find(
      (child): child is HTMLElement =>
        child instanceof HTMLElement &&
        child.dataset.messageRow === waiting.key,
    )
    if (!row) return
    waitingRef.current = null
    // Coming from below, the last call of a batch is the nearest one.
    const inside = row.querySelectorAll<HTMLElement>(ROW)
    go(
      waiting.delta === -1 && inside.length > 0
        ? inside[inside.length - 1]
        : row,
      waiting.delta,
    )
  })
  const step = useCallback<StepToMessage>(
    (delta) => {
      const container = containerRef.current
      const content = contentRef.current
      if (!container || !content) return
      const nodes = Array.from(content.querySelectorAll<HTMLElement>(ROW))
      // The innermost: a batch holds its calls, and would be found again and
      // again from each of them.
      const current = nodes.reduce(
        (last, node, index) =>
          node.contains(document.activeElement) ? index : last,
        -1,
      )
      if (current === -1) {
        const start = firstStep(container, nodes, delta)
        if (start) go(start, delta)
        return
      }
      const next = nodes[current + delta]
      const from = rowIndex(nodes[current])
      if (next && Math.abs(rowIndex(next) - from) <= 1) {
        go(next, delta)
        return
      }
      const row = flatRows[from + delta]
      if (!row) return
      waitingRef.current = { key: row.key, delta }
      mountRow(row.key)
    },
    [containerRef, contentRef, flatRows, go, mountRow],
  )
  useImperativeHandle(stepRef, () => step, [step])
}
