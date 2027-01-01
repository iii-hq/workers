import type { Host } from '@iii-dev/console-ui'
import { type RefObject, useRef } from 'react'
import { z } from 'zod'
import { BROWSER_ON_FIELD_EVENT_FUNCTION_ID } from '../lib/browser'
import { useBrowserSessionEvent } from '../lib/events'
import { compose, input, type Typing } from './typing'

const focus = z.object({
  session_id: z.string(),
  rev: z.number(),
  field: z
    .object({
      by: z.string(),
      mode: z.string(),
      rect: z.tuple([z.number(), z.number(), z.number(), z.number()]).nullish().catch(null),
      max: z.number().nullish().catch(null),
      length: z.number().nullish().catch(null),
      selection: z.tuple([z.number(), z.number()]).nullish().catch(null),
    })
    .nullable(),
})

/** The person's field in the page: what the local keyboard has to know of it. */
export interface RemoteField {
  mode: string
  /** Where it is in the picture: x, y, width and height. */
  rect: readonly number[] | null
  /** How many more characters it takes. */
  room: number
}

/** Whether a tap at `point` of the picture is on `field`, and the field takes a keyboard. */
export function takesKeyboard(field: RemoteField | null, point: { x: number; y: number } | null) {
  if (!field?.rect || !point || field.mode === 'none') return false
  const [x, y, width, height] = field.rect
  return point.x >= x && point.x <= x + width && point.y >= y && point.y <= y + height
}

export function keyboardMode(payload: unknown, sessionId: string, lastRev: number) {
  const event = focus.safeParse(payload)
  if (!event.success || event.data.session_id !== sessionId || event.data.rev <= lastRev) return
  const { field, rev } = event.data
  if (field?.by !== 'person') return { rev, mode: 'none', rect: null, room: Number.POSITIVE_INFINITY }
  const { mode, rect = null, max, length, selection } = field
  // What is selected gives way to what is typed.
  const selected = selection ? Math.abs(selection[1] - selection[0]) : 0
  const room = max == null || length == null ? Number.POSITIVE_INFINITY : Math.max(0, max - length + selected)
  return { rev, mode, rect, room }
}

// An empty textarea gives some phone keyboards nothing to backspace over.
function reset(field: HTMLTextAreaElement) {
  field.value = '\n'
  field.setSelectionRange(1, 1)
}

interface Props {
  host: Host
  sessionId: string
  fieldRef: RefObject<HTMLTextAreaElement | null>
  surfaceRef: RefObject<HTMLDivElement | null>
  touch: RefObject<boolean>
  /** Kept here for the tap on a field that has the focus already: then the page tells nothing new. */
  remote: RefObject<RemoteField | null>
  typing: Typing
}

/** The local keyboard works out the text. Only the page shows it. */
export function TypingField({ host, sessionId, fieldRef, surfaceRef, touch, remote, typing }: Props) {
  const composed = useRef<string | null>(null)
  /** The room there was when the composition began: the page counts what it took since. */
  const room = useRef(Number.POSITIVE_INFINITY)
  const revision = useRef(0)
  useBrowserSessionEvent({
    host,
    sessionId,
    enabled: typeof navigator !== 'undefined' && navigator.maxTouchPoints > 0,
    functionId: BROWSER_ON_FIELD_EVENT_FUNCTION_ID,
    fnId: 'iii::browser-ui::field',
    onEvent(payload) {
      const next = keyboardMode(payload, sessionId, revision.current)
      if (!next) return
      revision.current = next.rev
      remote.current = next
      const field = fieldRef.current
      if (!field || !touch.current || !surfaceRef.current?.contains(document.activeElement)) return
      if (next.mode === 'none') {
        if (field === document.activeElement) surfaceRef.current.focus({ preventScroll: true })
        return
      }
      field.inputMode = next.mode
      field.focus({ preventScroll: true })
    },
  })

  return (
    <textarea
      ref={fieldRef}
      aria-label="Type into the page"
      className="br-ui-vp-typing"
      tabIndex={-1}
      autoComplete="off"
      autoCapitalize="off"
      autoCorrect="off"
      spellCheck={false}
      onFocus={(e) => reset(e.currentTarget)}
      onBlur={() => {
        composed.current = null
      }}
      onCopy={(e) => e.preventDefault()}
      onCut={(e) => e.preventDefault()}
      onCompositionStart={() => {
        composed.current = ''
        room.current = remote.current?.room ?? Number.POSITIVE_INFINITY
      }}
      onCompositionEnd={(e) => {
        if (composed.current === null) return
        compose(typing, composed.current, e.data, room.current)
        composed.current = null
        reset(e.currentTarget)
      }}
      onInput={(e) => {
        const edit = e.nativeEvent as InputEvent
        if (composed.current !== null) {
          if (touch.current && edit.inputType === 'insertCompositionText') {
            compose(typing, composed.current, edit.data ?? '', room.current)
            composed.current = edit.data ?? ''
          }
          return
        }
        input(typing, edit)
        reset(e.currentTarget)
      }}
    />
  )
}
