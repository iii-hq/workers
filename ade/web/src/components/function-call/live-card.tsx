import { getDateTimeFormat } from '@iii-dev/console-ui/format'
import { type ReactNode, useState } from 'react'
import { useLive } from '@/hooks/use-live-text'

const TICK_MS = 30_000

/**
 * What a worker drew, drawn again on the shared clock. Its card may read the
 * time while drawing ("for 2m") and has no way to say so, and the host around
 * it draws again only when the call's data changes. A renderer that gives the
 * card up on the way (`null`) keeps what it drew last: only the host can ask
 * the next one, and it does with the next change.
 */
export function LiveCard({
  node,
  draw,
}: {
  /** What `draw` returned to the host just now. */
  node: ReactNode
  /** Must not throw: nobody would draw the card again after that. */
  draw: () => ReactNode
}) {
  'use no memo' // calling `draw` again is the point
  const tick = useLive(() => {
    const { date, clock } = getDateTimeFormat()
    return `${Math.floor(Date.now() / TICK_MS)} ${date} ${clock}`
  })
  // The host hands over another `draw` with each change, also where what it
  // returned is the same text.
  const [card, setCard] = useState({ draw, tick, drawn: node })
  if (card.draw !== draw) {
    setCard({ draw, tick, drawn: node })
    return node
  }
  if (card.tick === tick) return card.drawn
  const drawn = draw() ?? card.drawn
  setCard({ draw, tick, drawn })
  return drawn
}
