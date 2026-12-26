/**
 * What iii cloud's worker says of the fixes of this machine, as much of it as Needs you shows: a ready fix is told by its
 * changes, in its agent's words, and by what is known of each test.
 */
import type { AttentionItem } from './types'

export interface FixFile {
  file: string
  /** Lines. Absent: the file isn't text. */
  added?: number
  removed?: number
  is?: 'new' | 'deleted'
}

export interface FixChange {
  /** The agent's words. Absent: it said nothing of these files. */
  what?: string
  files: FixFile[]
  /** `seen`: this machine saw the test pass. `said`: only the agent says so. Absent: nobody said. */
  tested?: string
  /** What the fix is about, where it isn't the first of them. */
  main?: boolean
}

export interface Fix {
  handoff_id: string
  session_id: string
  environment_id: string
  deployment_number?: number | null
  worker?: string | null
  about?: string
  state: string
  commit?: string | null
  pull_url?: string | null
  /** The one its deploy merges. None where it isn't production. */
  pull_request?: number | null
  /** The main one first, or what is new since the person wrote. Absent from an older worker. */
  changes?: FixChange[]
  /** The files that aren't in `changes`. */
  more_files?: number
}

export type Tested = 'seen' | 'said' | 'no' | 'unknown'
/** What this version doesn't know of a test is not known. */
export const testedOf = (change: Pick<FixChange, 'tested'> | undefined): Tested =>
  change?.tested === 'seen' || change?.tested === 'said' || change?.tested === 'no' ? change.tested : 'unknown'

/** The change that says whether the fix itself was tested: the first one, unless another is marked. */
export const mainOf = (fix: Pick<Fix, 'changes'>): FixChange | undefined =>
  fix.changes?.find((c) => c.main) ?? fix.changes?.[0]

/** Of the main change: whether what broke was tested, apart from the app building and starting. */
export const FIX_TESTED: Record<Tested, string> = {
  seen: 'The fix itself was tested',
  said: 'Its agent says it tested the fix',
  no: "The fix itself wasn't tested",
  unknown: 'Not known if the fix was tested',
}
/** Of one change of the list. */
export const CHANGE_TESTED: Record<Tested, string> = {
  seen: 'Tested',
  said: 'Its agent says it tested this',
  no: 'Not tested',
  unknown: 'Not known if it was tested',
}

/** A fix is ready only once the app ran here and stayed up, on its very commit. */
export const checkedWords = (machine: string | null | undefined): string =>
  `Builds and starts on ${machine || 'this machine'}`

/** What its button does, for who points at it or hears it. */
export const deployHint = (fix: Pick<Fix, 'pull_request'>): string | undefined =>
  fix.pull_request ? `Merges PR #${fix.pull_request} and puts it live` : undefined

export const fixTitle = (fix: Pick<Fix, 'deployment_number' | 'worker'>): string =>
  `Fix ${fix.deployment_number ? `#${fix.deployment_number} ` : fix.worker ? `for ${fix.worker} ` : ''}ready`

/** The fix an item of Needs you is about, when its changes are known. Commits of the person's keep their own row. */
export function fixOfItem(item: Pick<AttentionItem, 'subject'>, fixes: readonly Fix[]): Fix | null {
  if (item.subject?.type !== 'fix') return null
  try {
    const of = JSON.parse(item.subject.value) as { environment?: string; commit?: string }
    return (
      fixes.find(
        (f) =>
          f.state === 'ready' &&
          f.about !== 'unpublished' &&
          !!f.commit &&
          f.commit === of.commit &&
          f.environment_id === of.environment &&
          !!f.changes?.length,
      ) ?? null
    )
  } catch {
    return null
  }
}

/** What the item says and the row doesn't: why the last try was refused, a cause that wasn't found, commits left out. */
export function fixNote(description: string | null): string | null {
  if (!description) return null
  if (/Checked on this machine\. Deploy it to /.test(description))
    return /Leaves out your .*$/s.exec(description)?.[0] ?? null
  return /Checked, but the cause wasn't found\..*$/s.exec(description)?.[0] ?? description
}
