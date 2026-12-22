/** What a person does to a problem. Each says how it went; the worker's events bring the change to every view. */

import { iii, type JsonObject } from '@iii-dev/native-ui'
import type { Cause, Look, Problem, Rule } from './model/api'
import { ruleSaid, why } from './model/words'
import { FN, forget, load, remember, toast } from './store'

/** Calls a write; a failure is a toast that begins with `Couldn’t` and `what`. */
async function act(what: string, fn: string, payload: JsonObject): Promise<JsonObject | null> {
  if (!iii.env.online) {
    toast('The engine is not connected', 'error')
    return null
  }
  try {
    return await iii.call<JsonObject>(fn, payload)
  } catch (e) {
    toast(`Couldn’t ${what}: ${why(e)}`, 'error')
    // Something else may have happened to it: show what is there.
    void load()
    return null
  }
}

/** Asks an agent why. It begins at the error given, else at the last one. */
export async function findOut(p: Problem, more: { errorId?: string; hint?: string } = {}): Promise<boolean> {
  const payload: JsonObject = { group_id: p.id }
  if (more.errorId) payload.occurrence_id = more.errorId
  if (more.hint?.trim()) payload.hypothesis = more.hint.trim()
  return (await act('start an agent', FN.investigate, payload)) !== null
}

export async function stopLooking(look: Look): Promise<boolean> {
  return (await act('stop it', FN.stop, { investigation_id: look.id })) !== null
}

/** Keeps a problem quiet until `rule` ends it. */
export async function silence(p: Problem, rule: Rule): Promise<boolean> {
  if (!(await act('silence it', FN.ignore, { group_id: p.id, rule: rule as JsonObject }))) return false
  remember({ id: p.id, title: p.title, said: ruleSaid(rule, p.worker), ids: [p.id], status: 'ignored' })
  return true
}

/** Closes a problem and the ones that came with it, and says what became of them. */
export async function close(p: Problem, untilVersion: boolean, others: readonly Problem[] = []): Promise<boolean> {
  const payload = (id: string): JsonObject => ({ group_id: id, until_version_change: untilVersion })
  if (!(await act('close it', FN.resolve, payload(p.id)))) return false
  const ids = [p.id]
  for (const o of others) if (await act(`close “${o.title}”`, FN.resolve, payload(o.id))) ids.push(o.id)
  const until = untilVersion ? 'Closed until a new version' : 'Closed'
  const n = ids.length - 1
  const said = n ? `${until}, with the ${n === 1 ? 'one' : n} that came with it` : until
  remember({ id: p.id, title: p.title, said, ids, status: 'resolved' })
  return true
}

/** Takes the last decision on each back. The worker refuses when something else happened since. */
export async function undo(ids: readonly string[]): Promise<boolean> {
  let all = true
  for (const id of ids) {
    if (await act('take it back', FN.undo, { group_id: id })) forget(id)
    else all = false
  }
  return all
}

/** Hears one again that was silent, with a way back for as long as the toast stays. */
export async function hearAgain(p: Problem): Promise<void> {
  if (!(await act('open it', FN.unignore, { group_id: p.id }))) return
  if (await iii.ui.toast(`${p.title} is open again`, { action: 'Undo' })) await undo([p.id])
}

export async function openAgain(p: Problem): Promise<void> {
  if (!(await act('open it', FN.reopen, { group_id: p.id }))) return
  if (await iii.ui.toast(`${p.title} is open again`, { action: 'Undo' })) await undo([p.id])
}

export async function copy(text: string, said = 'Copied'): Promise<void> {
  try {
    await iii.clipboard.writeText(text)
    toast(said)
  } catch (e) {
    toast(`Couldn’t copy: ${why(e)}`, 'error')
  }
}

/** Opens a link somebody wrote on a problem: the app asks first, with the address in view. */
export const openLink = (url: string) => {
  iii.openUrl(url).catch((e: unknown) => toast(`Couldn’t open it: ${why(e)}`, 'error'))
}

/** The conversation an agent looks into a problem in. */
export async function openChat(sessionId: string): Promise<void> {
  const opened = await iii.chat.open(sessionId).catch(() => false)
  if (!opened) toast('The Chat did not open it', 'error')
}

export const openProblem = (id: string): void => {
  void iii.nav.push('problem', { id })
}

const short = (text: string, most: number) => (text.length > most ? `${text.slice(0, most)}…` : text)

/** Where a cause points in the code: `inventory/src/sync.rs, line 88`. */
export const codeOf = (cause: Cause): string | null => {
  const at = cause.evidence.find((e) => e.kind === 'code' && e.path)
  return at ? `${at.path}${at.line === null ? '' : `, line ${at.line}`}` : null
}

/** The message that asks an agent for the fix. The person reads it, changes it and sends it. */
export function fixMessage(p: Problem, cause: Cause): string {
  const where = codeOf(cause)
  const steps = cause.fix?.steps.length ? cause.fix.steps.map((s) => `- ${s}`).join('\n') : ''
  return [
    `Fix "${p.title}" in ${p.worker}.`,
    `Cause: ${short(cause.summary, 2000)}${where ? ` (${where})` : ''}`,
    cause.fix ? ['Do:', short(cause.fix.text, 4000), steps].filter(Boolean).join('\n') : 'Find a fix for it.',
    `Then open a pull request, and write its address on the problem with sentinel::groups::link (group_id: "${p.id}").`,
  ].join('\n\n')
}
