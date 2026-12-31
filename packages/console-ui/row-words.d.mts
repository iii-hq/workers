/**
 * What became of a call, for the words on its row. `waiting`: held for the
 * person's approval. `declined`: refused by a person or a rule, it never ran.
 * `stopped`: cut off before it returned, so its effects are unknown.
 * `unread`: it ended in an error the console has not fetched yet, so nobody
 * can say here whether it failed, was declined or was stopped.
 * `unanswered`: the turn ended without a result for it, so it may never have
 * started (a Stop while an earlier call ran).
 */
export type CallState =
  | 'waiting'
  | 'running'
  | 'done'
  | 'failed'
  | 'declined'
  | 'stopped'
  | 'unread'
  | 'unanswered'

/** `['read', 'reading', 'read']`: to read, is reading, has read. */
export type ActionForms = readonly [base: string, running: string, done: string]

/** The state of a call as a `FunctionCallRenderer` receives it. */
export declare function callState(message: {
  readonly running?: boolean
  readonly pendingApproval?: boolean
  readonly output?: unknown
}): CallState

/**
 * One plain sentence for the row: `Reading a.ts`, `Read a.ts`, `Failed to
 * read a.ts`, `Declined to read a.ts`, `Stopped reading a.ts`. A waiting,
 * unread or unanswered call only names the action: `Read a.ts`.
 */
export declare function actionTitle(state: CallState, forms: ActionForms, thing?: string): string

/**
 * The title of a call that runs a command or code: what the agent said it is
 * for, else `actionTitle` with a general `thing` (`Ran a command`). The command
 * is in the opened row. A call that waits for approval gets the plain sentence,
 * and the card shows what runs.
 * `state` is for an answer that holds an error the call itself does not show.
 */
export declare function intentTitle(
  message: {
    readonly description?: string
    readonly running?: boolean
    readonly pendingApproval?: boolean
    readonly output?: unknown
  },
  forms: ActionForms,
  thing: string,
  state?: CallState,
): string

/**
 * What failed among the entries of a batch (`{ success: false, error }`)
 * inside a call that itself succeeded. `all`: nothing worked. `line`: the
 * reason, or `1 of 3 failed`. Undefined when nothing failed. `quote: false`
 * gives `failed` alone, without the entry's error.
 */
export declare function failedEntries(
  results: unknown,
  options?: { quote?: boolean },
): { all: boolean; line?: string } | undefined

/**
 * The files a sentence names: one by its name, with the link that opens it,
 * several by their count (`3 files`). Undefined without a path to name.
 */
export declare function namedFiles(paths: readonly unknown[]):
  | {
      thing: string
      link?: { text: string; to: { file: string; line?: number } }
    }
  | undefined

/**
 * Why a command or a script that ended did not succeed (`exit 3`, `killed`,
 * `timed out`), from an answer with `exit_code` and `timed_out`. Undefined when
 * it did, or when nothing tells. What it printed is in the opened row.
 */
export declare function commandFailure(output: unknown): string | undefined
