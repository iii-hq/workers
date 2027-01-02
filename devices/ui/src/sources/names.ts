/** `Mac mini` → `mac-mini`: what the worker takes as an id. */
export function idFrom(name: string, taken: readonly string[]): string {
  const slug = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 34)
  const base = slug || 'source'
  let id = base
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`
  return id
}

/** The secret a source's token is kept under. */
export const secretFor = (id: string) => `DEVICES_${id.replaceAll('-', '_').toUpperCase()}`
