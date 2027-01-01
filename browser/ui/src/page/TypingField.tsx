import type { Host } from '@iii-dev/console-ui'
import { type RefObject, useRef } from 'react'
import { z } from 'zod'
import { BROWSER_ON_FIELD_EVENT_FUNCTION_ID } from '../lib/browser'
import { useBrowserSessionEvent } from '../lib/events'
import { compose, input, type Typing } from './typing'

const focus = z.object({
  session_id: z.string(),
  rev: z.number(),
  field: z.object({ by: z.string(), mode: z.string() }).nullable(),
})

export function keyboardMode(payload: unknown, sessionId: string, lastRev: number) {
  const event = focus.safeParse(payload)
  if (!event.success || event.data.session_id !== sessionId || event.data.rev <= lastRev) return
  const { field, rev } = event.data
  return { rev, mode: field?.by === 'person' ? field.mode : 'none' }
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
  typing: Typing
}

/** The local keyboard works out the text. Only the page shows it. */
export function TypingField({ host, sessionId, fieldRef, surfaceRef, touch, typing }: Props) {
  const composed = useRef<string | null>(null)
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
      }}
      onCompositionEnd={(e) => {
        if (composed.current === null) return
        compose(typing, composed.current, e.data)
        composed.current = null
        reset(e.currentTarget)
      }}
      onInput={(e) => {
        const edit = e.nativeEvent as InputEvent
        if (composed.current !== null) {
          if (touch.current && edit.inputType === 'insertCompositionText') {
            compose(typing, composed.current, edit.data ?? '')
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
