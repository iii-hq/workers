/**
 * A mic in every box where more than a word is written: a comment, a commit
 * message, a card's description, on the console's pages and the workers' own.
 * It comes with the cursor and stands in the box's corner, so no page has to
 * add one. What is said goes in at the cursor, as with the dictation key. Where
 * the box is out of sight while somebody dictates into it, the pill of `../keys`
 * shows the recording.
 */

import type { Host } from '@iii-dev/console-ui'
import { IconButton } from '@iii-dev/console-ui'
import { X } from '@iii-workers/icons'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { createRoot } from 'react-dom/client'
import type { DictationKeys } from '../keys'
import { useFnAvailable } from '../keys'
import { doctor } from '../lib/client'
import { type DictationController, useDictation, useDictationLevel } from '../lib/dictation'
import { useDictationKey } from '../lib/dictation-key-setting'
import { deepActiveElement } from '../lib/focus-target'
import { dictationShortcutLabel, MicButton, useMicPointer } from '../lib/mic'
import type { Ready } from '../lib/ready'
import { FIELD_MIC, type Place, placeIn, proseField, showsField } from './place'

/** While somebody types, the mic steps back for this long, so that it hides no letter. */
const TYPING_MS = 1_200
/** Beside the letters. Phones and input methods give their keys no name. */
const WRITING_KEYS = new Set(['Backspace', 'Enter', 'Unidentified', 'Process'])

/** Put the mic on the page; the answer takes it away. */
export function installFieldMic(host: Host, controller: DictationController, keys: DictationKeys, ready: Ready): () => void {
  const root = createRoot(document.createElement('div'))
  root.render(<FieldMic host={host} controller={controller} keys={keys} ready={ready} />)
  return () => root.unmount()
}

function FieldMic({ host, controller, keys, ready }: { host: Host; controller: DictationController; keys: DictationKeys; ready: Ready }) {
  const { state } = useDictation(controller)
  const idle = state.status === 'idle' || state.status === 'error'
  const [field, setField] = useState<HTMLTextAreaElement | null>(null)
  /** The box the running dictation was started in, from this mic. */
  const [own, setOwn] = useState<HTMLTextAreaElement | null>(null)
  const [available, setAvailable] = useState(false)

  useEffect(() => { if (idle) setOwn(null) }, [idle])
  // A press that was let go beside the mic started nothing: what starts next is not this mic's.
  useEffect(() => {
    const elsewhere = (event: Event) => {
      if (event.target instanceof Element && event.target.closest(FIELD_MIC)) return
      const { status } = controller.getState()
      if (status !== 'idle' && status !== 'error') return
      setOwn((now) => {
        if (now) keys.captureTarget(null)
        return null
      })
    }
    window.addEventListener('pointerdown', elsewhere, true)
    window.addEventListener('keydown', elsewhere, true)
    return () => {
      window.removeEventListener('pointerdown', elsewhere, true)
      window.removeEventListener('keydown', elsewhere, true)
    }
  }, [controller, keys])

  useEffect(() => {
    const look = () => {
      const active = deepActiveElement()
      // A finger puts the focus on the mic itself: the box stays the one it is for.
      if (!active?.closest(FIELD_MIC)) setField(proseField(active))
    }
    // The focus is nowhere between two boxes, so it is looked at afterwards.
    const later = () => window.setTimeout(look, 0)
    look()
    document.addEventListener('focusin', look)
    document.addEventListener('focusout', later)
    return () => {
      document.removeEventListener('focusin', look)
      document.removeEventListener('focusout', later)
    }
  }, [])

  // Asked for the first box, not for everybody who opens the console.
  const wanted = field !== null
  useEffect(() => {
    if (!wanted || available) return
    let cancelled = false
    doctor(host.iii).then(() => { if (!cancelled) setAvailable(true) }).catch(() => {})
    return () => { cancelled = true }
  }, [host, wanted, available])

  const shown = idle ? field : own
  if (!available || !shown) return null
  return <MicIn field={shown} controller={controller} keys={keys} ready={ready} running={own !== null && !idle} onPress={() => {
    if (!idle) return
    setOwn(shown)
    keys.captureTarget(shown)
  }} />
}

function MicIn({ field, controller, keys, ready, running, onPress }: {
  field: HTMLTextAreaElement
  controller: DictationController
  keys: DictationKeys
  ready: Ready
  running: boolean
  onPress: () => void
}) {
  const { state, cancel } = useDictation(controller)
  const level = useDictationLevel(controller)
  const pointer = useMicPointer(controller, keys.finish)
  const [dictationKey] = useDictationKey()
  const shortcut = dictationShortcutLabel(useFnAvailable(keys), dictationKey)
  const layer = useLayer(field)
  const place = usePlace(field)
  const typing = useTyping(field)
  if (!layer || !place) return null
  return createPortal(
    <span
      className="voice-field-mic"
      data-typing={(typing && !running) || undefined}
      data-running={running || undefined}
      style={place}
      onPointerEnter={ready.soon}
      // The cursor stays in the box; a finger takes it away, so that no keyboard comes up.
      onMouseDown={(event) => event.preventDefault()}
      onPointerDownCapture={onPress}
      onClickCapture={(event) => { if (event.detail === 0) onPress() }}
    >
      {running ? (
        <IconButton label="Cancel dictation" tooltip="Discard" className="voice-field-cancel"
          disabled={state.status === 'stopping'} onClick={() => void cancel()}>
          <X />
        </IconButton>
      ) : null}
      <MicButton pointer={pointer} className="voice-composer-btn voice-field-btn" phase={state.status} level={level} shortcut={shortcut} />
    </span>,
    layer,
  )
}

/**
 * A place of its own at the end of the page, new for each box: an open dialog
 * takes a press on what was there before it for one that closes it.
 */
function useLayer(field: HTMLElement): HTMLElement | null {
  const [layer, setLayer] = useState<HTMLElement | null>(null)
  useLayoutEffect(() => {
    const made = document.createElement('div')
    made.dataset.iiiUi = 'voice'
    made.className = 'voice-field-layer'
    // The page looks up from the box for its size and theme; so does the mic.
    field.ownerDocument.body.append(made)
    setLayer(made)
    return () => made.remove()
  }, [field])
  return layer
}

function usePlace(field: HTMLTextAreaElement): Place | null {
  const [place, setPlace] = useState<Place | null>(null)
  useLayoutEffect(() => {
    let frame = 0
    const measure = () => {
      frame = 0
      const box = field.getBoundingClientRect()
      const next = field.isConnected
        ? placeIn(box, Math.max(0, field.offsetWidth - field.clientWidth - 2), showsField(field)) : null
      setPlace((now) => (now?.left === next?.left && now?.top === next?.top ? now : next))
    }
    const soon = () => { frame ||= requestAnimationFrame(measure) }
    measure()
    const size = new ResizeObserver(soon)
    size.observe(field)
    size.observe(document.body)
    // A dialog that opens moves its box without a change of size.
    window.addEventListener('scroll', soon, { capture: true, passive: true })
    window.addEventListener('resize', soon)
    document.addEventListener('transitionend', soon, true)
    document.addEventListener('animationend', soon, true)
    // What loads above it moves the box, and no event says so.
    const slow = window.setInterval(soon, 500)
    return () => {
      cancelAnimationFrame(frame)
      window.clearInterval(slow)
      size.disconnect()
      window.removeEventListener('scroll', soon, { capture: true })
      window.removeEventListener('resize', soon)
      document.removeEventListener('transitionend', soon, true)
      document.removeEventListener('animationend', soon, true)
    }
  }, [field])
  return place
}

function useTyping(field: HTMLTextAreaElement): boolean {
  const [typing, setTyping] = useState(false)
  const timer = useRef(0)
  useEffect(() => {
    // Keys, not input: the words of a dictation and a paste hide nothing, and the mic is wanted again.
    const onKey = ({ key }: KeyboardEvent) => {
      if (key.length !== 1 && !WRITING_KEYS.has(key)) return
      setTyping(true)
      window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => setTyping(false), TYPING_MS)
    }
    field.addEventListener('keydown', onKey)
    return () => {
      field.removeEventListener('keydown', onKey)
      window.clearTimeout(timer.current)
      setTyping(false)
    }
  }, [field])
  return typing
}
