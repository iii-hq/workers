export const LONGEST = 48

/** Signs nobody sees: controls, those that turn the direction, and those
 *  Unicode calls letters or marks though they show nothing. With one of them
 *  "Grove" could stand beside iii's own Grove. */
const UNSEEN = /[\p{C}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]+/gu

/** A name out of a file as one short line: no breaks, no signs that can't be
 *  seen, none that turn the direction of what stands beside it. */
export function themeName(value: unknown, fileName: string): string {
  const clean = (text: string) =>
    [
      ...text
        .slice(0, 1000)
        .normalize('NFC')
        .replace(UNSEEN, ' ')
        // No towers of accents over the line above.
        .replace(/(\p{M}{2})\p{M}+/gu, '$1')
        .replace(/\s+/g, ' ')
        .trim(),
    ]
      .slice(0, LONGEST)
      .join('')
      .trim()
  const given = typeof value === 'string' ? clean(value) : ''
  return given || clean(fileName.replace(/\.jsonc?$/i, '')) || 'Theme'
}

/** A name whose id says all of it, but for capitals: "Tokyo Night". */
const SAYS_ALL = /^[a-z0-9]+(?:[ -][a-z0-9]+)*$/

/**
 * An id from the name: two names have the same one only if they differ in
 * nothing but capitals, or a space and a hyphen. Where the readable part leaves
 * something out ("Dark+", "夜", a very long name), a number of the name's own
 * stands behind it.
 */
export function themeIdFrom(name: string): string {
  const lower = name.toLowerCase()
  if (SAYS_ALL.test(lower) && lower.length <= LONGEST) {
    return lower.replaceAll(' ', '-')
  }
  const slug = lower
    .replace(/[^a-z0-9]+/g, '-')
    .slice(0, 30)
    .replace(/^-+|-+$/g, '')
  let hash = 2166136261
  // A space and a hyphen are the same here, too.
  for (const letter of lower.replaceAll('-', ' ')) {
    hash = Math.imul(hash ^ (letter.codePointAt(0) ?? 0), 16777619)
  }
  // No name of the first kind has two hyphens in a row in its id.
  return [slug, 'x', (hash >>> 0).toString(36)].filter(Boolean).join('--')
}
