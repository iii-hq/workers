/** One line without marks, for lists and notices. */
export function plain(source: string): string {
  return source
    .replace(/(`{3,}|~{3,})[\w+#.-]*/g, ' ')
    .replace(/!?\[([^\]\n]+)\]\([^)\s]+\)/g, '$1')
    .replace(/(\*\*|~~|`)/g, '')
    .replace(/^\s*(?:[>#]+|[-*•])\s+/gm, '')
    .replace(/\s+/g, ' ')
    .trim()
}
