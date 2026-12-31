/**
 * What the composer says about permissions in a chat iii's own mode (Manual,
 * Auto, Full) does not decide: one on Claude Code, which has a mode of its
 * own, or one with no approval worker, where nothing asks but a side chat of
 * another harness's chat. Pure; the hook that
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
  /** Asks before anything changes, as iii's Manual does. */
  asksFirst?: boolean
  /** Where a click leads: to what decides here. */
  opens: { settings: string[] } | { project: string } | { workers: true }
}

const DECIDES = 'Claude Code decides itself what it asks.'

const ASKS = {
  label: 'Claude Code asks',
  description: 'Claude Code asks before it edits files or runs commands.',
  asksFirst: true,
}

/** Claude Code's permission modes, as its settings name them. */
const CLAUDE_MODES: Record<
  string,
  { label: string; description: string; asksFirst?: boolean }
> = {
  default: ASKS,
  // The same mode by the name its command line has for it.
  manual: ASKS,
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
    asksFirst: true,
  },
  dontAsk: {
    label: 'Only what rules allow',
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

const whereSkippingIsSet = (project: string | null): PermissionNote['opens'] =>
  project ? { project } : { settings: [GENERAL_ANCHOR.skipPermissions] }

/**
 * A chat on Claude Code. `mode` is what its worker reports it runs in, `null`
 * for a chat it does not know yet; `skips` is {@link settingSkips}. Either one
 * is enough to say that prompts are skipped: a change of the setting reaches a
 * running chat at its next message, and nobody should count on being asked.
 * `decidedBy`: the project whose own setting counts instead of the general one.
 * `limited`: the chat was started to ask the person. Its worker runs it in the
 * mode that asks, and no setting makes it skip. While that isn't known (`null`),
 * a setting that skips leaves both open.
 */
export function claudeCodePermissions(
  mode: string | null,
  skips: boolean | null,
  decidedBy: string | null = null,
  limited: boolean | null = false,
): PermissionNote {
  const opens = whereSkippingIsSet(decidedBy)
  if (mode === SKIPS || (skips === true && limited === false))
    return {
      label: 'Skips prompts',
      description: `${NOT_III} ${SKIP_SUBTITLE}`,
      asksNothing: true,
      opens,
    }
  const open = skips === true && limited === null
  const known = open
    ? undefined
    : CLAUDE_MODES[mode ?? (limited ? 'default' : '')]
  return {
    label: known?.label ?? 'Claude Code decides',
    description: `${NOT_III} ${known?.description ?? DECIDES}`,
    asksNothing: false,
    asksFirst: known?.asksFirst,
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

/** A side chat that iii runs for a chat of another harness: that chat's rules
 *  are asked about each call (the harness's `side_chat/consult/judge.rs`).
 *  `decidedBy`: that chat's project, as in {@link claudeCodePermissions}. */
export function asItsChat(decidedBy: string | null): PermissionNote {
  return {
    label: 'Same as its chat',
    description:
      'This side chat asks you where its chat would ask. If that chat skips prompts, commands and edits run here without asking, too.',
    asksNothing: false,
    opens: whereSkippingIsSet(decidedBy),
  }
}

/** What a click on a note does: it leads away from the chat. */
export function permissionNoteLeadsTo({ opens }: PermissionNote): string {
  if ('workers' in opens) return 'Opens the Workers page.'
  if ('project' in opens) return "Opens the project's settings."
  return 'Opens Settings.'
}
