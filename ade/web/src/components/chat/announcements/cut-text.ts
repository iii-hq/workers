/** `text` on one line, cut at a word to `max` characters with an ellipsis. */
export function cutText(text: string, max: number): string {
  const line = text.replace(/\s+/g, ' ').trim()
  if (line.length <= max) return line
  const kept = line
    .slice(0, max)
    .replace(/\s\S*$/, '')
    // Half of a character that takes two.
    .replace(/[\uD800-\uDBFF]$/, '')
  return `${kept}…`
}
