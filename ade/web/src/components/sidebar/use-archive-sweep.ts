import {
  type PointerEvent as ReactPointerEvent,
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from 'react'

/** Marks the button a sweep starts from, with what it does. */
export const SWEEP_HANDLE = 'data-sweep'
export type SweepKind = 'archive' | 'settle'
/** Less is a hand that shook on a click. */
const STARTS_AFTER = 6
/** How close to its end the list begins to scroll under the pointer. */
const EDGE = 28
const NONE: ReadonlySet<string> = new Set()

/** The row at this height, or the last one above it. */
function rowAt(list: HTMLElement, y: number): string | undefined {
  const { top, bottom } = list.getBoundingClientRect()
  const at = Math.min(Math.max(y, top), bottom - 1)
  let id: string | undefined
  for (const row of list.querySelectorAll<HTMLElement>(
    '[data-conversation-id]',
  )) {
    if (id !== undefined && row.getBoundingClientRect().top > at) break
    id = row.dataset.conversationId
  }
  return id
}

/**
 * Press the settle or archive button of one chat and drag along the list: the
 * chats in between go with it, as in T3 Code. Letting go outside the list, Escape or
 * leaving the window does nothing. With a mouse or a pen: a finger scrolls.
 */
export function useSweep({
  listRef,
  takes,
  run,
}: {
  listRef: RefObject<HTMLElement | null>
  /** The chats that go along from `from` to `to`, both counted in. */
  takes: (kind: SweepKind, from: string, to: string) => readonly string[]
  run: (kind: SweepKind, ids: readonly string[]) => void
}) {
  const [swept, setSwept] = useState<ReadonlySet<string>>(NONE)
  const latest = useRef({ takes, run })
  useEffect(() => {
    latest.current = { takes, run }
  })
  const stop = useRef<(() => void) | null>(null)
  useEffect(() => () => stop.current?.(), [])

  const start = useCallback(
    (event: ReactPointerEvent) => {
      const button = (event.target as Element).closest?.(`[${SWEEP_HANDLE}]`)
      const kind: SweepKind =
        button?.getAttribute(SWEEP_HANDLE) === 'settle' ? 'settle' : 'archive'
      const from = button?.closest<HTMLElement>('[data-conversation-id]')
        ?.dataset.conversationId
      const list = listRef.current
      if (
        !from ||
        !list ||
        event.button !== 0 ||
        !event.isPrimary ||
        event.pointerType === 'touch'
      )
        return
      stop.current?.()
      const { pointerId, clientX, clientY } = event
      let began = false
      let taken: readonly string[] = []
      let y = clientY
      let scrolling: ReturnType<typeof setInterval> | undefined
      const show = (ids: readonly string[]) => {
        if (
          ids.length === taken.length &&
          ids.every((id, i) => id === taken[i])
        )
          return
        taken = ids
        setSwept(ids.length === 0 ? NONE : new Set(ids))
      }
      const reach = () => {
        const to = rowAt(list, y)
        show(to === undefined ? [] : latest.current.takes(kind, from, to))
      }
      const scroll = () => {
        const { top, bottom } = list.getBoundingClientRect()
        const by = y < top + EDGE ? -1 : y > bottom - EDGE ? 1 : 0
        if (by === 0) return
        list.scrollTop += by * 12
        reach()
      }
      const over = (e: PointerEvent) => {
        const box = list.getBoundingClientRect()
        return (
          e.clientX >= box.left &&
          e.clientX <= box.right &&
          e.clientY >= box.top &&
          e.clientY <= box.bottom
        )
      }
      const move = (e: PointerEvent) => {
        if (e.pointerId !== pointerId) return
        // The release was never heard: nothing is done for it.
        if ((e.buttons & 1) === 0) return end()
        if (!began) {
          if (
            Math.hypot(e.clientX - clientX, e.clientY - clientY) < STARTS_AFTER
          )
            return
          began = true
          scrolling = setInterval(scroll, 40)
        }
        e.preventDefault()
        y = e.clientY
        if (over(e)) reach()
        else show([])
      }
      const up = (e: PointerEvent) => {
        if (e.pointerId !== pointerId) return
        const ids = began && over(e) ? taken : []
        end()
        if (ids.length > 0) latest.current.run(kind, ids)
      }
      const key = (e: KeyboardEvent) => {
        if (e.key !== 'Escape' || !began) return
        e.preventDefault()
        e.stopPropagation()
        close(true)
      }
      // The row itself can be dragged, and the button would take the click.
      const prevent = (e: Event) => e.preventDefault()
      const click = (e: MouseEvent) => {
        if (e.detail !== 0) e.stopPropagation()
      }
      /** `held`: the button is still pressed, and its click comes later. */
      const close = (held: boolean) => {
        stop.current = null
        clearInterval(scrolling)
        document.removeEventListener('pointermove', move, true)
        document.removeEventListener('pointerup', up, true)
        document.removeEventListener('pointercancel', end, true)
        document.removeEventListener('keydown', key, true)
        document.removeEventListener('dragstart', prevent, true)
        document.removeEventListener('selectstart', prevent, true)
        window.removeEventListener('blur', end)
        taken = []
        setSwept(NONE)
        if (!began) return
        document.addEventListener('click', click, true)
        const free = () => {
          document.removeEventListener('click', click, true)
          document.removeEventListener('pointerup', letGo, true)
          document.removeEventListener('pointerdown', free, true)
        }
        // The click of this press comes right after its release, if at all.
        const letGo = () => void setTimeout(free)
        if (!held) return letGo()
        document.addEventListener('pointerup', letGo, true)
        // Let go where nobody heard it: the next press is a new one.
        document.addEventListener('pointerdown', free, true)
      }
      const end = () => close(false)
      stop.current = end
      document.addEventListener('pointermove', move, true)
      document.addEventListener('pointerup', up, true)
      document.addEventListener('pointercancel', end, true)
      document.addEventListener('keydown', key, true)
      document.addEventListener('dragstart', prevent, true)
      document.addEventListener('selectstart', prevent, true)
      window.addEventListener('blur', end)
    },
    [listRef],
  )
  return { swept, start }
}
