/** What a person does to a schedule. Each says how it went; the worker's events bring the change to every view. */

import { iii, type JsonObject, type NodeRef } from '@iii-dev/native-ui'
import { type Run, readRun, readSchedule, type Schedule } from './model/api'
import { nextOf, skipOf } from './model/fires'
import type { Form } from './model/sentence'
import { expressionOf } from './model/sentence'
import { isDense, nameOf, stamp, why } from './model/words'
import { askRun, canSave, clock, FN, load, now, ranAsked, toast } from './store'

/** Calls a write; a failure is a toast that begins with `what`. */
async function act(what: string, fn: string, payload: JsonObject): Promise<JsonObject | null> {
  if (!iii.env.online) {
    toast('The engine is not connected', 'error')
    return null
  }
  try {
    return await iii.call<JsonObject>(fn, payload)
  } catch (e) {
    toast(`Couldn’t ${what}: ${why(e)}`, 'error')
    // It may be gone, or changed by someone else: show what is there.
    void load()
    return null
  }
}

/** Runs it now, once for a double tap: another tap waits until that run ends. */
export async function runNow(s: Schedule): Promise<Run | null> {
  if (!askRun(s.id)) return null
  const answer = await act(`run ${nameOf(s)}`, FN.run, { id: s.id })
  const run = answer && readRun(answer.run)
  ranAsked(s.id, run && run.status === 'running' ? run.id : null, s.saved?.timeoutMs ?? 0)
  if (answer) toast(`${nameOf(s)} is running`)
  return run
}

export async function pause(s: Schedule): Promise<void> {
  if (await act(`pause ${nameOf(s)}`, FN.pause, { id: s.id })) toast(`Paused ${nameOf(s)}`)
}

export async function resume(s: Schedule): Promise<void> {
  if (await act(`resume ${nameOf(s)}`, FN.resume, { id: s.id })) toast(`${nameOf(s)} runs again`)
}

/**
 * The run of `s` that can be skipped, the next one; null when there is none,
 * for one that fires all the time and for one that is not ours to change.
 */
export const canSkip = (s: Schedule): number | null =>
  s.saved && !isDense(s) && !skipOf(s, now()) ? nextOf(s, undefined, now()) : null

/** The next run, at `at`, does not happen; the ones after it do. */
export async function skip(s: Schedule, at: number): Promise<void> {
  const when = stamp(clock(), at, now())
  if (await act(`skip ${nameOf(s)}`, FN.skip, { id: s.id, scheduled_at: at })) toast(`${nameOf(s)} skips ${when}`)
}

export async function undoSkip(s: Schedule, at: number): Promise<void> {
  const when = stamp(clock(), at, now())
  const payload = { id: s.id, scheduled_at: at, undo: true }
  if (await act(`bring back the run of ${nameOf(s)}`, FN.skip, payload)) toast(`${nameOf(s)} runs at ${when} after all`)
}

/** One that cannot run is deleted too: there is nothing else to do with it. */
export const canDelete = (s: Schedule): boolean => canSave() && (s.saved !== null || s.broken !== null)

/** Resolves true when it is gone. */
export async function remove(s: Schedule): Promise<boolean> {
  const sure = await iii.ui.confirm({
    title: `Delete ${nameOf(s)}?`,
    message: 'It stops running, and its history goes with it.',
    confirm: 'Delete',
    destructive: true,
  })
  if (!sure || !(await act(`delete ${nameOf(s)}`, FN.remove, { id: s.id }))) return false
  toast(`Deleted ${nameOf(s)}`)
  return true
}

/** Gives a schedule another time, with a way back for as long as the toast stays. */
export async function reschedule(s: Schedule, form: Form, timezone: string, said: string): Promise<void> {
  const written = expressionOf(form)
  if (!s.saved || 'error' in written) return
  const { expression } = written
  const answer = await act(`move ${nameOf(s)}`, FN.update, {
    id: s.id,
    revision: s.saved.revision,
    expression,
    timezone,
  })
  const after = answer && readSchedule(answer.schedule)
  if (!after?.saved) return
  if (!(await iii.ui.toast(said, { kind: 'success', action: 'Undo' }))) return
  const back = { id: s.id, revision: after.saved.revision, expression: s.expression, timezone: s.timezone }
  if (await act('undo', FN.update, back)) toast(`${nameOf(s)} is back at its time`)
}

/** Opens a schedule's page, at one of its runs when one is given. */
export const open = (s: Schedule | { id: string }, run?: string): void => {
  void iii.nav.push('schedule', run ? { id: s.id, run } : { id: s.id })
}

/** The actions of a schedule under the finger. Only a saved one can be changed from here. */
export async function scheduleMenu(s: Schedule, anchor: NodeRef | null): Promise<void> {
  const items: [label: string, icon: string, act: () => unknown, destructive?: boolean][] = [
    ['Open', 'arrow-right', () => open(s)],
  ]
  if (s.saved && canSave()) {
    items.push(['Run now', 'circle-play', () => runNow(s)])
    const skipped = skipOf(s, now())
    const next = canSkip(s)
    if (skipped) items.push(['Undo skip', 'undo-2', () => undoSkip(s, skipped.at)])
    else if (next !== null) items.push([`Skip ${stamp(clock(), next, now())}`, 'ban', () => skip(s, next)])
    items.push(s.enabled ? ['Pause', 'pause', () => pause(s)] : ['Resume', 'play', () => resume(s)], [
      'Edit',
      'pencil',
      () => iii.nav.push('new', { id: s.id }),
    ])
  }
  if (canDelete(s)) items.push(['Delete', 'trash-2', () => remove(s), true])
  const choice = await iii.ui.actionMenu(anchor, {
    title: nameOf(s),
    subtitle: s.expression,
    actions: items.map(([label, icon, , destructive]) => ({ label, icon, destructive })),
  })
  await items[choice]?.[2]()
}
