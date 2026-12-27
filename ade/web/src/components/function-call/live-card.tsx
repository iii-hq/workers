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
  const tick = useLive(() => Math.floor(Date.now() / TICK_MS))
  const [card, setCard] = useState({ node, tick, drawn: node })
  if (card.node !== node) {
    setCard({ node, tick, drawn: node })
    return node
  }
  if (card.tick === tick) return card.drawn
  const drawn = draw() ?? card.drawn
  setCard({ node, tick, drawn })
  return drawn
}
