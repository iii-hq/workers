/**
 * An ACP agent's options in one chat: its mode and its other lists and
 * switches, as acp-client keeps them per chat.
 */

export interface AgentOptionChoice {
  value: string
  name: string
  description: string | null
}

export interface AgentOption {
  id: string
  name: string
  description: string | null
  type: 'select' | 'boolean'
  /** It decides which of the agent's actions ask first. */
  permission: boolean
  value: string | boolean | null
  values: AgentOptionChoice[]
}

/** A sentence for the person for each permission mode that means something else there. */
export interface ModeSays {
  manual?: string
  auto?: string
}

export interface AgentOptionsView {
  /** Grows with each write: a view with a lower one is older. */
  rev: number
  options: AgentOption[]
  /** The chat has its own record; without it the values are the defaults. */
  chosen: boolean
  /** acp-client shows each permission request of the chat. */
  asks: boolean
  /**
   * What acp-client allows in the chat on its own: every request, reads and
   * file changes in its folder, nothing, or what the chat's permission mode
   * says (`chat`: every request on Full, else nothing).
   */
  autoAllow: boolean | 'edits' | 'chat'
  /** The chat's permission mode sets the agent's mode too, while none is picked. */
  modeFollows: boolean
  /** What a permission mode of the chat means for this agent, where that differs from iii's own. */
  modeSays?: ModeSays
}

/** `<harness><suffix>`: `acp-codex::harness::options::get`, … */
export const AGENT_OPTIONS_SUFFIXES = {
  get: '::harness::options::get',
  set: '::harness::options::set',
  reset: '::harness::options::reset',
  onChanged: '::harness::options::on-changed',
} as const

function record(raw: unknown): Record<string, unknown> {
  return raw && typeof raw === 'object' && !Array.isArray(raw)
    ? (raw as Record<string, unknown>)
    : {}
}

function str(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null
}

function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : []
}

function parseChoice(raw: unknown): AgentOptionChoice[] {
  const r = record(raw)
  const value = str(r.value)
  return value
    ? [{ value, name: str(r.name) ?? value, description: str(r.description) }]
    : []
}

function parseOption(raw: unknown): AgentOption[] {
  const r = record(raw)
  const id = str(r.id)
  // A type the ADE has no control for is left out, not guessed at.
  if (!id || (r.type !== 'select' && r.type !== 'boolean')) return []
  return [
    {
      id,
      name: str(r.name) ?? id,
      description: str(r.description),
      type: r.type,
      permission: r.permission === true,
      value:
        typeof r.value === 'string' || typeof r.value === 'boolean'
          ? r.value
          : null,
      values: list(r.values).flatMap(parseChoice),
    },
  ]
}

function parseModeSays(raw: unknown): ModeSays {
  const r = record(raw)
  return {
    manual: str(r.manual) ?? undefined,
    auto: str(r.auto) ?? undefined,
  }
}

/** The view `get`, `set` and `reset` answer and `on-changed` carries; null without a `rev`. */
export function parseAgentOptions(raw: unknown): AgentOptionsView | null {
  const r = record(raw)
  if (typeof r.rev !== 'number' || !Number.isFinite(r.rev)) return null
  return {
    rev: r.rev,
    options: list(r.options).flatMap(parseOption),
    chosen: r.chosen === true,
    asks: r.asks === true,
    // An older acp-client sends no level: its boolean is the whole of it.
    autoAllow:
      r.auto_allow_level === 'edits' || r.auto_allow_level === 'chat'
        ? r.auto_allow_level
        : r.auto_allow === true,
    modeFollows: r.mode_follows === true,
    ...(r.mode_says ? { modeSays: parseModeSays(r.mode_says) } : {}),
  }
}

/**
 * What decides the chat's permission requests instead of its permission mode:
 * a mode picked in the agent's list, or acp-client's settings. Null where the
 * permission mode decides. The composer shows this or the permission mode,
 * never both, since only one of them counts.
 */
export function requestsRule(
  view: AgentOptionsView,
): 'Shows requests' | 'Allows edits' | 'Allows all' | null {
  if (view.asks || view.autoAllow === false) return 'Shows requests'
  if (view.autoAllow === 'edits') return 'Allows edits'
  return view.autoAllow === true ? 'Allows all' : null
}
