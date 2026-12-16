/**
 * Skip permission prompts in Claude Code (workers project
 * `claude-code-skip-permissions`, contract §1, §2 and §5), pure: the global
 * setting and the project override as they come off the wire, and the words
 * of the switch, the project dialog's section and their confirmation. The
 * views only draw them; the apps port the same words.
 *
 * - **Global** (`harness::chat-settings`, §1): `claude_code.skip_permissions`,
 *   a boolean, off by default (D1). A harness without the feature leaves
 *   `claude_code` out of its answer, and every control hides (D8).
 * - **Project** (`harness::projects`, the record's `skip_permissions`, §2):
 *   `{mode: "inherit" | "on" | "off"}`; absent or malformed is `inherit`
 *   (records stored before the feature).
 *
 * The harness resolves the two for each `claude-code` turn (§3); nothing here
 * decides what a turn runs with.
 */

/** The harness the setting applies to: its row in `harness::harnesses::list`. */
export const CLAUDE_CODE_HARNESS_ID = 'claude-code'

/** The flag Claude Code runs with when prompts are skipped (§4). */
export const SKIP_FLAG = '--dangerously-skip-permissions'

/* ── the global setting (§1) ────────────────────────────────────────── */

/** `claude_code` in the chat settings. */
export interface ClaudeCodeSettings {
  skipPermissions: boolean
}

/**
 * `claude_code` out of a chat settings answer: null when the harness sent
 * none (an older harness, D8), else its switch, off unless it says `true`.
 */
export function parseClaudeCodeSettings(
  settings: Record<string, unknown> | null | undefined,
): ClaudeCodeSettings | null {
  const raw = settings?.claude_code
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  return {
    skipPermissions: (raw as Record<string, unknown>).skip_permissions === true,
  }
}

/** The `harness::chat-settings::set` patch that turns the switch on or off. */
export function skipPermissionsPatch(on: boolean): {
  claude_code: { skip_permissions: boolean }
} {
  return { claude_code: { skip_permissions: on } }
}

/* ── the project setting (§2) ───────────────────────────────────────── */

export type SkipPermissionsMode = 'inherit' | 'on' | 'off'

/** A project's `skip_permissions`. */
export interface ProjectSkipPermissions {
  mode: SkipPermissionsMode
}

const MODES = new Set<SkipPermissionsMode>(['inherit', 'on', 'off'])

/**
 * A project's `skip_permissions` out of the wire. Absent (a record stored
 * before the feature) follows the global switch; a value that is there but
 * can't be read asks (`off`), as the harness's turn does (§3, D10: doubt
 * never turns prompts off).
 */
export function parseProjectSkipPermissions(
  raw: unknown,
): ProjectSkipPermissions {
  if (raw === undefined || raw === null) return { mode: 'inherit' }
  if (typeof raw === 'object' && !Array.isArray(raw)) {
    const mode = (raw as Record<string, unknown>).mode
    if (typeof mode === 'string' && MODES.has(mode as SkipPermissionsMode)) {
      return { mode: mode as SkipPermissionsMode }
    }
  }
  return { mode: 'off' }
}

/* ── the words (§5) ─────────────────────────────────────────────────── */

/** The global switch, beside the Claude Code account settings. */
export const SKIP_TITLE = 'Skip permission prompts'
export const SKIP_SUBTITLE = `Claude Code runs with ${SKIP_FLAG}: it edits files, runs commands and uses tools without asking. Projects can override this. An agent's Claude Code sub-agents still ask.`

/** The confirmation that turning it on (or choosing Skip) asks for. */
export const CONFIRM_TITLE = 'Skip permission prompts?'
export const CONFIRM_CANCEL = 'Cancel'
export const CONFIRM_SKIP = 'Skip prompts'

/** The confirmation's body: every project that uses the default, or this one. */
export function confirmBody(scope: 'global' | 'project'): string {
  const where =
    scope === 'global'
      ? 'in every project that uses the default'
      : 'in this project'
  return `Claude Code will edit files, run commands and use tools without asking you first, ${where}. Turn this on only for folders and tools you trust. Conversations already open switch at their next message.`
}

/** The project dialog's section. */
export const SECTION_TITLE = 'Permission prompts'
export const SECTION_HELP = `Skip runs Claude Code with ${SKIP_FLAG} in this project's conversations.`

/** A choice's label; `inherit` names the current global value. */
export function choiceLabel(
  mode: SkipPermissionsMode,
  globalSkip: boolean,
): string {
  switch (mode) {
    case 'inherit':
      return globalSkip ? 'Default (Skip)' : 'Default (Ask)'
    case 'on':
      return 'Skip'
    case 'off':
      return 'Ask'
  }
}

/** What a `bad_setting` about `skip_permissions` says when the harness sent only the code. */
export const SKIP_REJECTED = 'Choose Default, Skip or Ask'
