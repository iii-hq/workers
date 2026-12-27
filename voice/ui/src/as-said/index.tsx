/**
 * "As I said it", where the person is looking: right above the composer that
 * took the text (the `voice-as-said` turn summary), or a small bar at the
 * bottom of the window when it was typed somewhere else. A click swaps the
 * tidied text for the words as they were heard, another swaps them back.
 */

import type { SessionTurnSummaryProps, SessionTurnSummaryRegistration } from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Undo2, X } from '@iii-workers/icons'
import { type MouseEvent, useLayoutEffect, useRef, useState } from 'react'
import { type AsSaid, isBeside, type Offer, useAsSaid } from '../lib/as-said'
import { isTouchPointer, releaseComposerFocus } from '../lib/focus-target'

const COPIED_MS = 2000

function Swap({ asSaid, offer }: { asSaid: AsSaid; offer: Offer }) {
  const { state, copy } = useCopyFlash(offer.raw, COPIED_MS)
  if (!offer.element) {
    return (
      <button type="button" className="voice-turn-action" title={offer.raw} onClick={copy}>
        <Undo2 size={16} /> {state === 'copied' ? 'Copied' : 'Copy it as I said it'}
      </button>
    )
  }
  const raw = offer.shown === 'raw'
  return (
    <button type="button" className="voice-turn-action" title={raw ? offer.text : offer.raw}
      onClick={(event: MouseEvent) => {
        asSaid.swap()
        // Typing takes the caret there; a finger did not ask for the keyboard.
        if (isTouchPointer(event.nativeEvent as PointerEvent)) releaseComposerFocus()
      }}>
      <Undo2 size={16} /> {raw ? 'Tidied up' : 'As I said it'}
    </button>
  )
}

export function createVoiceAsSaid(asSaid: AsSaid): SessionTurnSummaryRegistration {
  function VoiceAsSaid(_props: SessionTurnSummaryProps) {
    const offer = useAsSaid(asSaid)
    const here = useRef<HTMLDivElement>(null)
    const [mine, setMine] = useState(false)
    // Every open chat draws this row: only the one the text went to offers it.
    useLayoutEffect(() => setMine(offer !== null && isBeside(here.current, offer)), [offer])
    if (!offer?.composer) return null
    return (
      <div ref={here} className="voice-turn-summary" hidden={!mine}>
        <Swap asSaid={asSaid} offer={offer} />
      </div>
    )
  }
  return { id: 'voice-as-said', render: VoiceAsSaid }
}

/** The same for text typed into another field of the console. */
export function AsSaidBar({ asSaid }: { asSaid: AsSaid }) {
  const offer = useAsSaid(asSaid)
  if (!offer || offer.composer) return null
  return (
    <div className="voice-said-bar" role="status">
      <Swap asSaid={asSaid} offer={offer} />
      <button type="button" className="voice-turn-action" aria-label="Close" onClick={asSaid.end}><X size={16} /></button>
    </div>
  )
}
