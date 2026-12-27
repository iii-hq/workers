/* Which terminals belong to a chat, and which of them can come back.

   The worker keeps a terminal running after its pane is gone, and remembers
   the chat it was opened from. The functions up here only read that list; the
   calls at the bottom ask the worker. Anything that offers a chat its
   terminals goes through this file.

   The chat says what to show, never what is allowed: whether a terminal can
   be taken back is the worker's decision (`shell::pty::adopt`), which refuses
   one that somebody has on screen. */

import type { Host } from '@iii-dev/console-ui'
import { adoptTerminalSession } from './terminal-connection'

/**
 * The page's chat, read at the moment a terminal opens or comes back. A ref,
 * not a value: a terminal keeps the chat it was opened from, so nothing may
 * react when the page moves to another one.
 */
export type ChatRef = { readonly current: string | null | undefined }

/** One row of `shell::pty::sessions`, as far as this page reads it. */
export interface TerminalSummary {
  session_id: string
  cwd: string
  status: string
  /** The console page it belongs to: `shell` for this one. */
  ui: string | null
  /** The chat it was opened from; null for none. */
  conversation_id: string | null
  opened_at_ms: number
  /** Its program has ended, whatever `status` says. Its last output is still there. */
  exited: boolean
  /** The browser tab that has it on screen; absent while none has. */
  output_function_id?: string | null
}

/** A terminal this page holds again, with what the next attach needs. */
export interface ReturnedTerminal {
  sessionId: string
  cwd: string
  accessKey: string
  reconnectToken: string
}

const CALL_TIMEOUT_MS = 5_000
/** Past every sequence: the pane's own attach replays the output, once. */
const NO_REPLAY = Number.MAX_SAFE_INTEGER

/** `shell` in `iii::shell-ui::pty-output::console-…`, as the worker names it. */
export function terminalUi(outputFunctionId: string): string | null {
  return /^iii::(.+)-ui::pty-output::/.exec(outputFunctionId)?.[1] ?? null
}

/** The chat's terminals of one console page, oldest first. */
export function terminalsOfChat(
  sessions: readonly TerminalSummary[],
  conversationId: string,
  ui: string | null,
): TerminalSummary[] {
  return sessions
    .filter(
      (session) =>
        ui !== null &&
        session.ui === ui &&
        session.conversation_id === conversationId,
    )
    .sort((left, right) => left.opened_at_ms - right.opened_at_ms)
}

/**
 * On no screen: not in another pane, not in another browser. One whose program
 * has ended counts too, with its last output and its exit.
 */
export function canComeBack(session: TerminalSummary): boolean {
  return session.status === 'detached'
}

/** Every terminal the worker keeps, of every chat and page. */
export async function listTerminals(host: Host): Promise<TerminalSummary[]> {
  const { sessions } = await host.iii.call<{ sessions: TerminalSummary[] }>(
    'shell::pty::sessions',
    {},
    { timeoutMs: CALL_TIMEOUT_MS },
  )
  return sessions
}

/**
 * Take these terminals back, all at once. `onTaken` hears of each as its answer
 * arrives, not with the last one: from then on nobody but this page can reach
 * it. One that somebody else took first is left out.
 */
export async function bringBackTerminals(
  host: Host,
  outputFunctionId: string,
  terminals: readonly TerminalSummary[],
  onTaken: (terminal: ReturnedTerminal) => void,
): Promise<void> {
  await Promise.allSettled(
    terminals.map(async ({ session_id, cwd }) => {
      const adopted = await adoptTerminalSession(host, {
        session_id,
        output_function_id: outputFunctionId,
        cols: 80,
        rows: 24,
        after_sequence: NO_REPLAY,
      })
      onTaken({
        sessionId: session_id,
        cwd,
        accessKey: adopted.access_key,
        reconnectToken: adopted.reconnect_token,
      })
    }),
  )
}

/** Let go of a terminal without ending it, so another pane can show it. */
export function releaseTerminal(host: Host, terminal: ReturnedTerminal): void {
  void host.iii
    .call('shell::pty::detach', {
      session_id: terminal.sessionId,
      access_key: terminal.accessKey,
    })
    .catch(() => undefined)
}
