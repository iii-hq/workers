/**
 * How the page stood, kept per pane through `usePaneState`: the open bank and
 * how its memories were filtered, by name, never a memory. Read back here:
 * the browser may hold another version's shape.
 */

export interface KeptView {
  bank: string | null
  tag: string | null
  includeSuperseded: boolean
  /** Narrow panes: the bank is open, not the list. */
  drilled: boolean
}

const name = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null)

export function parseView(kept: unknown): KeptView {
  const view = (kept ?? {}) as Record<string, unknown>
  const bank = name(view.bank)
  if (bank === null) return { bank, tag: null, includeSuperseded: false, drilled: false }
  return {
    bank,
    tag: name(view.tag),
    includeSuperseded: view.includeSuperseded === true,
    drilled: view.drilled === true,
  }
}
