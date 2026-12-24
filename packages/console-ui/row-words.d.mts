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
 * What failed among the entries of a batch (`{ success: false, error }`)
 * inside a call that itself succeeded. `all`: nothing worked. `line`: the
 * reason, or `1 of 3 failed`. Undefined when nothing failed.
 */
export declare function failedEntries(results: unknown): { all: boolean; line?: string } | undefined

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
 * A command or an error line without the credentials people usually pass
 * there: `Authorization:`, `--token x`, `API_KEY=x`, an address's sign-in,
 * `curl -u`. Common forms, not every one. A row is on screen without anyone
 * opening it, so use it for every command and error you put there.
 */
export declare function withoutSecrets(command: string): string

/**
 * Why a command or a script that ended did not succeed (`exit 3 · no such
 * file`, `killed`, `timed out`), from an answer with `exit_code`, `timed_out`,
 * `stderr` and `stdout`. Undefined when it did, or when nothing tells.
 */
export declare function commandFailure(output: unknown): string | undefined
