import { X } from '@iii-workers/icons'
import { useRef } from 'react'
import {
  type AddQuestion,
  FunctionAllowlistTree,
} from '@/components/permissions/FunctionAllowlistTree'
import { SaveNotices } from '@/components/permissions/SaveNotices'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import type { GateListsState } from '@/hooks/use-gate-lists'
import {
  type EditableGateList,
  GATE_LIST_LABEL,
  type GateLists,
  splitNamespace,
} from '@/lib/backend/approval-gate-lists'
import type { FunctionEntry } from '@/lib/functions'

interface ListCopy {
  description: string
  /** The dialog's text: what being on the list does, and what it doesn't. */
  detail: string
  /** The picker is empty although the functions are loaded. */
  noneToPick: string
}

export const GATE_LIST_COPY: Record<EditableGateList, ListCopy> = {
  always_ask: {
    description: 'These wait for you, in every mode and every chat.',
    detail:
      'These wait for you in every mode and every chat; an entry with a namespace of its own, only there. An "approve always" for exactly that function in a chat still counts there, also one from before. What a rule or the policy denies stays denied.',
    noneToPick: 'No functions are connected.',
  },
  needs_no_human: {
    description:
      'A worker can mark a function as needing a person. For these the mark is ignored. That allows nothing by itself.',
    detail:
      "Their worker says a person must allow each call. Here you decide that its mark doesn't count, in every chat; for an entry with a namespace of its own, only there. That allows nothing by itself: the mode, your rules and your other lists still decide.",
    noneToPick: "No connected function's worker says it needs a person.",
  },
}

/** Asked before a mark is ignored, for one function or a whole branch. */
function markQuestion(
  ids: string[],
  functions: readonly FunctionEntry[],
): AddQuestion {
  const eachTime = ids.filter((id) =>
    functions.some(
      (entry) => entry.id === id && entry.needsHuman === 'each_time',
    ),
  )
  const without =
    'Without the mark, a call that the mode or a rule allows waits for you only if it is under Always ask me.'
  if (ids.length === 1) {
    return {
      title: `Ignore the mark of ${ids[0]}?`,
      description: `${
        eachTime.length > 0
          ? 'Its worker wants a person for every single call.'
          : 'Its worker says a person must allow each call.'
      } ${without}`,
      confirmLabel: 'Ignore mark',
    }
  }
  return {
    title: `Ignore the marks of ${ids.length} functions?`,
    description: `${ids.join(', ')}. Their workers say a person must allow each call.${
      eachTime.length > 0
        ? ` For ${eachTime.join(', ')} the worker wants a person for every single call.`
        : ''
    } ${without}`,
    confirmLabel: `Ignore ${ids.length} marks`,
  }
}

/** Agents can't call these at all, so no list changes anything for them. */
const HUMAN_ONLY_PREFIX = 'approval::'

/** What the picker of a list offers: for the mark, the functions that have it. */
function candidates(
  functions: readonly FunctionEntry[],
  list: EditableGateList,
): FunctionEntry[] {
  return functions.filter(
    (entry) =>
      !entry.id.startsWith(HUMAN_ONLY_PREFIX) &&
      (list === 'always_ask' || entry.needsHuman),
  )
}

/** Whether two entries name one function: a bare one is in every namespace. */
function sameFunction(one: string, other: string): boolean {
  const [[a, id], [b, otherId]] = [splitNamespace(one), splitNamespace(other)]
  return id === otherId && (a === null || b === null || a === b)
}

/** What both lists have, and that a pattern may have it too: which functions
 *  a pattern covers, only the gate reads. */
export function askingWins({
  always_ask,
  needs_no_human,
}: GateLists): string | null {
  const both = new Set(
    needs_no_human.flatMap((entry) => {
      const asked = always_ask.filter((other) => sameFunction(entry, other))
      return asked.length > 0 ? [entry, ...asked] : []
    }),
  )
  const pattern = always_ask.some((entry) => entry.includes('*'))
  if (both.size === 0 && !pattern) return null
  return [
    both.size > 0 ? `On both lists: ${[...both].join(', ')}. Asking wins.` : '',
    pattern
      ? 'A pattern under "Always ask me" also wins for every function it covers.'
      : '',
  ]
    .filter(Boolean)
    .join(' ')
}

export function AskingWins({ lists }: { lists: GateLists }) {
  const text = askingWins(lists)
  if (!text) return null
  return (
    <p className="text-pretty text-muted-foreground [overflow-wrap:anywhere]">
      {text}
    </p>
  )
}

/** Change one of the gate's lists: what the picker can't show one by one, the
 *  rest by ticking functions. */
export function GateListDialog({
  list,
  open,
  onClose,
  lists,
  functions,
  state,
}: {
  list: EditableGateList
  open: boolean
  onClose: () => void
  lists: GateLists
  functions: readonly FunctionEntry[]
  state: GateListsState
}) {
  const doneRef = useRef<HTMLButtonElement>(null)
  const copy = GATE_LIST_COPY[list]
  const entries = lists[list]
  const offered = candidates(functions, list)
  const offeredIds = new Set(offered.map((entry) => entry.id))
  /** Its box in the picker stands for the whole group, not for itself. */
  const isGroup = (id: string) =>
    offered.some((entry) => entry.id.startsWith(`${id}::`))
  const others = [...new Set(entries)].filter(
    (entry) => !offeredIds.has(entry) || isGroup(entry),
  )
  const set = (entry: string, listed: boolean) =>
    state.change({ list, entry, listed })

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose()
      }}
    >
      <DialogContent
        className="flex max-h-[80dvh] flex-col overflow-hidden [--dialog-max-width:36rem]"
        // Not the first Remove: Enter must not take an entry off by accident.
        initialFocus={() => doneRef.current}
      >
        <DialogHeader>
          <DialogTitle>{GATE_LIST_LABEL[list]}</DialogTitle>
          <DialogDescription>
            {copy.detail} While any of these lists has an entry, agents can't
            call configuration::set, ensure, register or migrate. With all of
            them empty, the mode and your rules decide about that again, but a
            change of these settings still waits for you.
          </DialogDescription>
        </DialogHeader>
        <div className="min-h-30 flex-1 overflow-y-auto overscroll-contain rounded-xl border border-border p-2">
          {others.length > 0 ? (
            <section
              aria-label="Listed one by one"
              className="mb-2 border-b border-border px-1 pb-2"
            >
              <p className="text-xs text-ink-faint">
                Patterns, functions that aren't in the list below, and those
                that are a group there. What a pattern covers has no tick below.
              </p>
              <ul className="mt-1">
                {others.map((entry) => (
                  <li
                    key={entry}
                    className="flex min-w-0 items-center justify-between gap-2"
                  >
                    <span className="min-w-0 break-all font-mono text-xs text-ink">
                      {entry}
                    </span>
                    <IconButton
                      label={`Remove ${entry}`}
                      size="sm"
                      onClick={() => set(entry, false)}
                    >
                      <X aria-hidden />
                    </IconButton>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
          <FunctionAllowlistTree
            functions={offered}
            allowlist={new Set(entries)}
            onAdd={(id) => set(id, true)}
            onRemove={(id) => set(id, false)}
            emptyHint={
              functions.length === 0
                ? 'Functions are still loading.'
                : copy.noneToPick
            }
            questionFor={
              list === 'needs_no_human'
                ? (ids) => markQuestion(ids, functions)
                : null
            }
          />
        </div>
        <AskingWins lists={lists} />
        <SaveNotices />
        <DialogFooter className="items-center">
          {state.saving ? (
            <span role="status" className="text-xs text-ink-faint">
              Saving
            </span>
          ) : null}
          <Button ref={doneRef} type="button" onClick={onClose}>
            Done
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
