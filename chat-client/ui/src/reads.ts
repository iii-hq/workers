/** One reading at a time: asked for again while it runs, it runs once more after, however often it was asked. */
export function oneAtATime(read: () => Promise<void>): () => Promise<void> {
  let running: Promise<void> | null = null
  let again = false
  const all = async () => {
    do {
      again = false
      await read()
    } while (again)
  }
  return () => {
    if (running) again = true
    else
      running = all().finally(() => {
        running = null
      })
    return running
  }
}

/** Of two readings of the same thing that run at once, the one that began first does not count after the other. */
export function lastWins<T>(read: () => Promise<T>): () => Promise<T | null> {
  let begun = 0
  let shown = 0
  return async () => {
    begun += 1
    const mine = begun
    const found = await read()
    if (mine < shown) return null
    shown = mine
    return found
  }
}
