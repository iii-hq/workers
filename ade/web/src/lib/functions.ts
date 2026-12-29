export interface FunctionEntry {
  id: string
  description: string
  /** The engine namespace it is registered in; the same id may be in several. */
  namespace?: string
  /** Its worker says a person must allow each call (`metadata.needs_human`);
   *  `each_time`: no "always" lifts that. */
  needsHuman?: true | 'each_time'
  /** Its worker says outright that it needs nobody (`needs_human: false`). */
  needsNobody?: true
}

/** Mock-only catalog for playground / examples `@` autocomplete. */
export const STATIC_FUNCTIONS: FunctionEntry[] = [
  { id: 'engine::echo', description: 'echo a string back' },
  { id: 'engine::list', description: 'list workers' },
  { id: 'engine::info', description: 'inspect a worker' },
  { id: 'functions::list', description: 'list every function' },
  { id: 'functions::info', description: 'inspect a function' },
  { id: 'engine::observers::list', description: 'list every observer' },
  { id: 'directory::index', description: 'index a worker skill bundle' },
  { id: 'directory::resolve', description: 'resolve an iii:// link' },
  {
    id: 'context::compact',
    description: 'compact a session now',
  },
  {
    id: 'session::messages',
    description: 'read a session transcript',
  },
]

export function fuzzyFilter(
  entries: FunctionEntry[],
  query: string,
  limit = 8,
): FunctionEntry[] {
  const q = query.trim().toLowerCase()
  if (!q) return entries.slice(0, limit)
  return entries
    .filter(
      (f) =>
        f.id.toLowerCase().includes(q) ||
        f.description.toLowerCase().includes(q),
    )
    .slice(0, limit)
}

export function getFunctionEntry(id: string): FunctionEntry | undefined {
  return STATIC_FUNCTIONS.find((f) => f.id === id)
}
