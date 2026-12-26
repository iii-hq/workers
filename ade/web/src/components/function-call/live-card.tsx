import { type ReactNode, useState } from 'react'
import { useLive } from '@/hooks/use-live-text'

const TICK_MS = 30_000

/**
 * What a worker drew, drawn again on the shared clock. Its card may read the
 * time while drawing ("for 2m") and has no way to say so, and the host around
 * it draws again only when the call's data changes.
 */
export function LiveCard({
  node,
  draw,
}: {
  /** What `draw` returned to the host just now. */
  node: ReactNode
  draw: () => ReactNode
}) {
  'use no memo' // calling `draw` again is the point
  const tick = useLive(() => Math.floor(Date.now() / TICK_MS))
  const [given, setGiven] = useState({ node, tick })
  if (given.node !== node) {
    setGiven({ node, tick })
    return node
  }
  return given.tick === tick ? node : draw()
}
