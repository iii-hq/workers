/**
 * What the composer says about permissions in a chat iii's own mode (Manual,
 * Auto, Full) does not decide: one on Claude Code, which has a mode of its
 * own, or one with no approval worker, where nothing asks. Pure; the hook that
 * reads Claude Code's mode is `use-claude-permission-mode`.
 */
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import {
  parseProjectSkipPermissions,
  SKIP_SUBTITLE,
  type SkipPermissionsMode,
} from './skip-permissions'

export interface PermissionNote {
  label: string
  /** What it means, in a sentence or two. */
  description: string
  /** Nothing is asked here. */
  asksNothing: boolean
  /** Where a click leads: to what decides here. */
  opens: { settings: string[] } | { project: string } | { workers: true }
}

const DECIDES = 'Claude Code decides itself what it asks.'

/** Claude Code's permission modes, as its settings name them. */
const CLAUDE_MODES: Record<string, { label: string; description: string }> = {
  default: {
    label: 'Claude Code asks',
    description: 'Claude Code asks before it edits files or runs commands.',
  },
  acceptEdits: {
    label: 'Accepts edits',
    description:
      'Claude Code edits files without asking, and asks before other actions.',
  },
  auto: {
    label: 'Claude Code auto',
    description: DECIDES,
  },
  plan: {
    label: 'Plans first',
    description:
      'Claude Code starts with a plan. Once you accept it, it goes on and may change files.',
  },
  dontAsk: {
    label: 'Allowed only',
    description:
      'Claude Code runs what its rules allow and refuses the rest, without asking.',
  },
}

const SKIPS = 'bypassPermissions'

const NOT_III = "Manual, Auto and Full don't apply here."

/** The project's id when its own setting decides about the prompts, not the
 *  general one. */
export function projectDecides(
  project: { id: string; skip_permissions?: unknown } | null | undefined,
): string | null {
  if (!project) return null
  const { mode } = parseProjectSkipPermissions(project.skip_permissions)
  return mode === 'inherit' ? null : project.id
}

/**
 * Whether the settings make a conversation's next turn skip Claude Code's
 * prompts, as the harness resolves it: the project decides unless it
 * inherits. `null` while either is not known.
 */
export function settingSkips(
  project: { skip_permissions?: unknown } | null | undefined,
  globalSkip: boolean | null,
): boolean | null {
  if (project === undefined) return null
  const mode: SkipPermissionsMode = parseProjectSkipPermissions(
    project?.skip_permissions,
  ).mode
  return mode === 'inherit' ? globalSkip : mode === 'on'
}

/**
 * A chat on Claude Code. `mode` is what its worker reports it runs in, `null`
 * for a chat it does not know yet; `skips` is {@link settingSkips}. Either one
 * is enough to say that prompts are skipped: a change of the setting reaches a
 * running chat at its next message, and nobody should count on being asked.
 * `decidedBy`: the project whose own setting counts instead of the general one.
 */
export function claudeCodePermissions(
  mode: string | null,
  skips: boolean | null,
  decidedBy: string | null = null,
): PermissionNote {
  const opens = decidedBy
    ? { project: decidedBy }
    : { settings: [GENERAL_ANCHOR.skipPermissions] }
  if (mode === SKIPS || skips === true)
    return {
      label: 'Skips prompts',
      description: `${NOT_III} ${SKIP_SUBTITLE}`,
      asksNothing: true,
      opens,
    }
  const known = mode === null ? undefined : CLAUDE_MODES[mode]
  return {
    label: known?.label ?? 'Claude Code decides',
    description: `${NOT_III} ${known?.description ?? DECIDES}`,
    asksNothing: false,
    opens,
  }
}

/** A chat on iii with no approval worker. */
export const NO_APPROVAL_WORKER: PermissionNote = {
  label: 'No prompts',
  description:
    'No approval worker is connected, so iii runs functions without asking.',
  asksNothing: true,
  opens: { workers: true },
}
