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
