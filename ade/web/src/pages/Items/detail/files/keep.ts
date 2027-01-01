/**
 * Keeps what was made for a key while its parts are the same. The viewer
 * draws a file again only when its item is another one, and a patch takes
 * time to read.
 */
export function createKeeper<Value>() {
  const kept = new Map<
    string,
    { parts: readonly unknown[]; value: Value; version: number }
  >()
  return (
    key: string,
    parts: readonly unknown[],
    make: (version: number) => Value,
  ): Value => {
    const there = kept.get(key)
    if (
      there?.parts.length === parts.length &&
      parts.every((part, index) => Object.is(part, there.parts[index]))
    )
      return there.value
    const version = (there?.version ?? 0) + 1
    const value = make(version)
    kept.set(key, { parts, value, version })
    return value
  }
}
