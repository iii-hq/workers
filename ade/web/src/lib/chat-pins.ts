/** A pin as the engine keeps it (`session::pin`), in the main chat's metadata. */
export interface ChatPin {
  /** When it was pinned (epoch ms, the engine's clock). */
  at: number
  /** Its place among the pins, the lowest on top. */
  position: number
}

/** Where a pin goes: on top, or right beside another pinned chat. */
export type PinPlace = { above?: string; below?: string }

export function pinIn(
  metadata: Readonly<Record<string, unknown>> | undefined,
): ChatPin | undefined {
  const pin = metadata?.pinned as Partial<ChatPin> | null | undefined
  return typeof pin?.at === 'number' && typeof pin.position === 'number'
    ? { at: pin.at, position: pin.position }
    : undefined
}

/** The pinned chats from top to bottom, in the engine's own order. */
export function inPinOrder(pins: Iterable<readonly [string, ChatPin]>) {
  return [...pins].sort(
    ([aId, a], [bId, b]) =>
      a.position - b.position || b.at - a.at || (aId < bId ? -1 : 1),
  )
}

/**
 * The pin `id` will about have at `place`, to show until the engine has
 * answered: one that is pinned stays where it is without a neighbour.
 */
export function pinAt(
  id: string,
  { above, below }: PinPlace,
  pins: Iterable<readonly [string, ChatPin]>,
  now: number,
): ChatPin {
  const all = inPinOrder(pins)
  const current = all.find(([other]) => other === id)?.[1]
  const others = all.filter(([other]) => other !== id)
  const beside = others.findIndex(([other]) => other === (above ?? below))
  if (beside === -1 && current) return current
  const place = beside === -1 ? 0 : beside + (above === undefined ? 1 : 0)
  const over = others[place - 1]?.[1].position
  const under = others[place]?.[1].position
  const position =
    over === undefined
      ? (under ?? 1) - 1
      : under === undefined
        ? over + 1
        : (over + under) / 2
  return { at: current?.at ?? now, position }
}
