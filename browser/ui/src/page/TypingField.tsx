import type { Host } from '@iii-dev/console-ui'
import { type RefObject, useImperativeHandle, useRef } from 'react'
import { z } from 'zod'
import { BROWSER_ON_FIELD_EVENT_FUNCTION_ID } from '../lib/browser'
import { useBrowserSessionEvent } from '../lib/events'
import { composition, input, type Typing } from './typing'

const focus = z.object({
  session_id: z.string(),
  rev: z.number(),
  field: z
    .object({
      by: z.string(),
      mode: z.string(),
      rect: z.tuple([z.number(), z.number(), z.number(), z.number()]).nullish().catch(null),
      max: z.number().nullish().catch(null),
    })
    .nullable(),
})

/** The person's field in the page: what the local keyboard has to know of it. */
export interface RemoteField {
  mode: string
  /** Where it is in the picture: x, y, width and height. */
  rect: readonly number[] | null
  /** It takes only so many letters. Which ones it took, nobody here knows in time. */
  limited: boolean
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
  if (field?.by !== 'person') return { rev, mode: 'none', rect: null, limited: false }
  const { mode, rect = null, max } = field
  return { rev, mode, rect, limited: max != null }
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
  /** Where a finger came down, until the page says that the field there has the focus. */
  tapped: RefObject<{ x: number; y: number } | null>
  /** Writes an unfinished word where it began. Says whether there was one. */
  finishRef: RefObject<(() => boolean) | null>
  typing: Typing
}

/** The local keyboard works out the text. Only the page shows it. */
export function TypingField({ host, sessionId, fieldRef, surfaceRef, touch, remote, tapped, finishRef, typing }: Props) {
  const composing = useRef<{ write: ReturnType<typeof composition>; text: string } | null>(null)
  const finish = () => {
    if (!composing.current) return false
    const { write, text } = composing.current
    composing.current = null
    write(typing, text)
    return true
  }
  useImperativeHandle(finishRef, () => finish)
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
      if (takesKeyboard(next, tapped.current)) tapped.current = null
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
      onBlur={finish}
      onCopy={(e) => e.preventDefault()}
      onCut={(e) => e.preventDefault()}
      onCompositionStart={() => {
        composing.current = { write: composition(typing), text: '' }
      }}
      onCompositionUpdate={(e) => {
        if (composing.current) composing.current.text = e.data
      }}
      onCompositionEnd={(e) => {
        if (composing.current) composing.current.text = e.data
        if (finish()) reset(e.currentTarget)
      }}
      onInput={(e) => {
        const edit = e.nativeEvent as InputEvent
        if (composing.current) {
          // A field with a limit, or one the page hasn't told of yet, gets the
          // finished word: a correction would take back letters for some that it
          // never took.
          const field = touch.current && !tapped.current ? remote.current : null
          if (field && !field.limited && edit.inputType === 'insertCompositionText') {
            composing.current.write(typing, edit.data ?? '')
          }
          return
        }
        input(typing, edit)
        reset(e.currentTarget)
      }}
    />
  )
}
