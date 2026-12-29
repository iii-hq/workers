// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From apps/web/src/components/pullRequest/PullRequestDetailPanel.tsx and
// PullRequestActionsMenu.tsx.
import { GitMerge } from '@iii-workers/icons'
import { useLayoutEffect, useRef, useState } from 'react'
import { MergeButton } from '@/components/pull-request/MergeButton'
import { PressAgain } from '@/components/pull-request/PressAgain'
import { useSecondClick } from '@/components/pull-request/use-second-click'
import {
  DropdownMenuCheckboxItem,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
} from '@/components/shadcn/dropdown-menu'
import { useRepositorySettings } from '@/hooks/use-repository-settings'
import {
  autoMergeWaits,
  chooseMethod,
  keepLastMethod,
  type MergeStep,
  methodLabel,
  readLastMethod,
  sureLabel,
} from '@/lib/merge-button'
import type { ItemAction, ItemAnswer } from '../types'
import {
  findAction,
  isQueued,
  mergeInput,
  mergeSwitches,
  methodsOf,
  primaryOf,
  wordsOf,
} from './allowed-actions'
import { useItemActions } from './item-actions'
import { MergeMessageNote, useMergeMessage } from './merge-message'

/** A draft, or one with conflicts, goes in no way. */
const canGoIn = ({ item }: ItemAnswer) =>
  item.state.category === 'open' && item.merge?.state !== 'conflict'

/** How it is merged: chosen for this one, else as set, else as last time. */
export function useMethod() {
  const { answer, worker } = useItemActions()
  const { item, can } = answer
  const [picked, setPicked] = useState<{ id: string; method: string }>()
  const [last, setLast] = useState(readLastMethod)
  const merge = findAction(can, 'merge') ?? findAction(can, 'auto_merge')
  const all = methodsOf(merge)
  const switches = mergeSwitches(merge)
  // For this one only: a branch is never deleted out of habit.
  const [ticked, setTicked] = useState<{ id: string; on: string[] }>()
  /** As the service has it. */
  const preset = switches.flatMap(({ field, value }) =>
    value === true ? field : [],
  )
  const on = ticked?.id === item.id ? ticked.on : preset
  const own = picked?.id === item.id ? picked.method : null
  const usual = useRepositorySettings(item.host, item.scope)
  // Auto-merge has its own already.
  const set = item.merge?.auto?.method
  const method = chooseMethod(all, own, set, usual.settings?.merge_method, last)
  // It can still become another one.
  const isUnknown = usual.isReading && !own
  const message = useMergeMessage(
    worker,
    answer,
    isUnknown ? null : method,
    usual,
  )
  return {
    all,
    method,
    message,
    /** Nothing goes in before the method and the message can be seen. */
    isPending: isUnknown || message.isPending,
    isUnsure: usual.isUnsure && !own,
    choose: (method: string) => {
      setPicked({ id: item.id, method })
      setLast(method)
      keepLastMethod(method)
    },
    nameOf: (method: string) =>
      merge?.choices?.find(({ id }) => id === method)?.name,
    switches,
    preset,
    on,
    turn: (field: string, isOn: boolean) =>
      setTicked({
        id: item.id,
        on: [...on.filter((one) => one !== field), ...(isOn ? [field] : [])],
      }),
  }
}
export type Method = ReturnType<typeof useMethod>

/** What the service says it sets off, and what is ticked. */
const alsoOf = (
  actions: readonly (ItemAction | undefined)[],
  { switches, on }: Pick<Method, 'switches' | 'on'>,
) =>
  [
    ...new Set([
      ...actions.flatMap((action) => action?.also ?? []),
      ...switches
        .filter(({ field }) => on.includes(field))
        .map(({ name }) => name),
    ]),
  ].join('; ')

/**
 * What a merge does besides, such as deleting the branch: said where it is
 * always seen, since it can be ticked already when the item comes.
 */
export function MergeNote({
  method: { switches, preset, on, isUnsure, message },
}: {
  method: Method
}) {
  const { answer } = useItemActions()
  // Going in by itself it does what the service has; the ticks are for "now".
  const waits = primaryOf(answer)?.kind === 'waits'
  const also = alsoOf(
    ['merge', 'auto_merge'].map((name) => findAction(answer.can, name)),
    { switches, on: waits ? preset : on },
  )
  const canMerge = ['merge', 'auto_merge'].some((name) =>
    findAction(answer.can, name),
  )
  if (!canGoIn(answer)) return null
  return (
    <>
      {also ? (
        <p
          dir="auto"
          className="px-4 pb-1 text-xs text-warn-strong wrap-anywhere"
        >
          Merging it also does this: {also}
        </p>
      ) : null}
      <MergeMessageNote message={message} isForNow={waits} />

      {isUnsure && canMerge ? (
        <p role="status" className="px-4 pb-1 text-xs text-ink-faint">
          It couldn’t be read what is set for merging in this project. Check the
          method before you merge.
        </p>
      ) : null}
    </>
  )
}

/** Merges, or lets the service do it, with the method the person sees. */
export function MainMergeButton({
  does,
  action,
  method,
}: {
  does: MergeStep
  action: ItemAction
  method: Method
}) {
  const { answer, busy, run } = useItemActions()
  const { item } = answer
  const place = useRef<HTMLSpanElement>(null)
  // Merged, the button goes, and the focus would go with it.
  useLayoutEffect(() => {
    const here = place.current
    return () => {
      if (!here?.contains(document.activeElement)) return
      // Another pane can have a menu of its own.
      const pane = here.closest('[data-item-pane]') ?? document
      pane.querySelector<HTMLElement>('[data-item-more]')?.focus()
    }
  }, [])
  return (
    <span ref={place} className="contents">
      <MergeButton
        does={does}
        name={`${item.label} in ${item.scope}`}
        commit={item.branch?.head_sha ?? ''}
        base={item.branch?.base ?? ''}
        method={method.method}
        methodName={method.nameOf(method.method)}
        provider={item.provider}
        also={alsoOf([action], method)}
        queues={!!action.queues}
        why={action.blocked?.why}
        busy={!!busy || method.isPending}
        message={JSON.stringify(method.message.input)}
        sending={busy?.action === action.action}
        onConfirm={() =>
          void run(action, {
            ...mergeInput(action, method.method, method.on),
            ...method.message.input,
          })
        }
      />
    </span>
  )
}

/** What of merging isn't the main button: now, later, not at all, and how. */
export function MergeMenu({
  method: {
    all,
    method,
    choose,
    nameOf,
    switches,
    on,
    turn,
    message,
    isPending,
  },
}: {
  method: Method
}) {
  const { answer, busy, run, start } = useItemActions()
  const { item, can } = answer
  const primary = primaryOf(answer)
  const waits = primary?.kind === 'waits'
  const inQueue = isQueued(answer)
  const now = inQueue ? undefined : findAction(can, 'merge')
  const later = findAction(can, 'auto_merge')
  const commit = item.branch?.head_sha ?? ''
  const base = item.branch?.base ?? ''
  const second = useSecondClick(
    [
      item.id,
      commit,
      base,
      method,
      now?.queues,
      later?.queues,
      alsoOf([now, later], { switches, on }),
      JSON.stringify(message.input),
    ].join(' '),
  )
  const isOpen = canGoIn(answer)
  const off = findAction(can, inQueue ? 'leave_queue' : 'stop_auto_merge')
  const isMain = (does: string) =>
    primary?.kind === 'merge' && primary.does === does
  const twice = [
    // While it waits, or could: the way around that.
    ...(isOpen && now && (waits || isMain('turn-on-auto-merge'))
      ? [
          {
            action: now,
            label: now.queues ? 'Add to the merge queue' : 'Merge now',
            does: 'merge' as const,
          },
        ]
      : []),
    // With nothing missing the service would merge at once: that is "Merge".
    ...(isOpen &&
    later &&
    !isMain('turn-on-auto-merge') &&
    item.merge?.state !== 'ready'
      ? [
          {
            action: later,
            label: 'Turn on auto-merge',
            does: 'turn-on-auto-merge' as const,
          },
        ]
      : []),
  ]
  const hasMethods = isOpen && !!now && (all.length > 1 || switches.length > 0)
  if (twice.length === 0 && !off && !hasMethods) return null
  return (
    <>
      <PressAgain
        isArmed={twice.some(({ action }) => second.isArmed(action.action))}
      />
      <DropdownMenuSeparator />
      {twice.map(({ action, label, does }) => {
        const isArmed = second.isArmed(action.action)
        const why = action.blocked?.why
        const queues = !!action.queues
        const also = alsoOf([action], { switches, on })
        const what =
          does === 'merge' && queues
            ? label
            : methodLabel(method, nameOf(method))
        return (
          <DropdownMenuItem
            key={action.action}
            closeOnClick={isArmed}
            disabled={!!busy || !!why || isPending}
            data-agent-confirm={`${label} ${item.label} in ${item.scope}`}
            aria-description={`${what}: ${item.label} in ${item.scope}, commit ${commit.slice(0, 7)} into ${base}.${also ? ` It also does this: ${also}.` : ''}`}
            {...second.props(
              action.action,
              () =>
                void run(action, {
                  ...mergeInput(action, method, on),
                  ...message.input,
                }),
            )}
          >
            <GitMerge aria-hidden />
            <span className="flex max-w-64 min-w-0 flex-col">
              <span>
                {isArmed
                  ? sureLabel(does, {
                      commit,
                      base,
                      method,
                      methodName: nameOf(method),
                      provider: item.provider,
                      queues,
                    })
                  : label}
              </span>
              {why || action === later ? (
                <span className="text-xs text-ink-faint">
                  {why ?? autoMergeWaits(item.provider, queues)}
                </span>
              ) : null}
            </span>
          </DropdownMenuItem>
        )
      })}
      {off ? (
        <DropdownMenuItem disabled={!!busy} onClick={() => start(off)}>
          <GitMerge aria-hidden />
          {wordsOf(off).label}
        </DropdownMenuItem>
      ) : null}
      {hasMethods ? (
        <>
          {twice.length > 0 || off ? <DropdownMenuSeparator /> : null}
          <DropdownMenuRadioGroup value={method} onValueChange={choose}>
            {waits ? (
              <DropdownMenuLabel>If you merge it now</DropdownMenuLabel>
            ) : null}
            {all.map((one) => (
              <DropdownMenuRadioItem key={one} value={one} closeOnClick={false}>
                {methodLabel(one, nameOf(one))}
              </DropdownMenuRadioItem>
            ))}
          </DropdownMenuRadioGroup>
          {switches.map(({ field, name }) => (
            <DropdownMenuCheckboxItem
              key={field}
              checked={on.includes(field)}
              closeOnClick={false}
              onCheckedChange={(isOn) => turn(field, isOn)}
            >
              {name}
            </DropdownMenuCheckboxItem>
          ))}
        </>
      ) : null}
    </>
  )
}
