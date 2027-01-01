import { useState } from 'react'
import { SaveNotices } from '@/components/permissions/SaveNotices'
import { Button } from '@/components/shadcn/button'
import { type GateListsState, useGateLists } from '@/hooks/use-gate-lists'
import {
  type EditableGateList,
  GATE_LIST_LABEL,
} from '@/lib/backend/approval-gate-lists'
import type { FunctionEntry } from '@/lib/functions'
import { useSaveNotices } from '@/lib/save-notices'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import {
  AskingWins,
  askingWins,
  GATE_LIST_COPY,
  GateListDialog,
} from './GateListDialog'

function count(entries: readonly string[]): string {
  if (entries.length === 0) return 'Nothing listed'
  return `${entries.length} ${entries.length === 1 ? 'entry' : 'entries'}`
}

/** Settings › Permissions: the lists that stand over every mode. */
export function GateListRows({ functions }: { functions: FunctionEntry[] }) {
  return <GateListRowsView state={useGateLists()} functions={functions} />
}

export function GateListRowsView({
  state,
  functions,
}: {
  state: GateListsState
  functions: FunctionEntry[]
}) {
  const [open, setOpen] = useState<EditableGateList | null>(null)
  const { view, loadError } = state

  const noticeRow =
    useSaveNotices().length > 0 ? (
      <li className="py-3">
        <SaveNotices />
      </li>
    ) : null

  if (!view) {
    return (
      <>
        <SettingsRow
          id={GENERAL_ANCHOR.alwaysAsk}
          label={GATE_LIST_LABEL.always_ask}
          description={GATE_LIST_COPY.always_ask.description}
          meta={
            loadError ? (
              <span role="alert" className="text-destructive">
                Not loaded: {loadError}
              </span>
            ) : (
              'Loading'
            )
          }
          action={
            loadError ? (
              <Button
                type="button"
                variant="outline"
                onClick={() => {
                  setOpen(null)
                  state.reload()
                }}
              >
                Try again
              </Button>
            ) : (
              <Button type="button" variant="outline" disabled>
                Manage
              </Button>
            )
          }
        />
        {noticeRow}
      </>
    )
  }

  const { lists, known } = view
  // The gate was replaced by one without this list.
  if (open && !known[open]) setOpen(null)
  const manage = (list: EditableGateList) => {
    // Somebody may have changed them elsewhere since.
    state.reload()
    setOpen(list)
  }
  const row = (list: EditableGateList, id: string) =>
    known[list] ? (
      <SettingsRow
        id={id}
        label={GATE_LIST_LABEL[list]}
        description={GATE_LIST_COPY[list].description}
        meta={count(lists[list])}
        action={
          <Button type="button" variant="outline" onClick={() => manage(list)}>
            Manage
          </Button>
        }
      />
    ) : null

  return (
    <>
      {row('always_ask', GENERAL_ANCHOR.alwaysAsk)}
      {row('needs_no_human', GENERAL_ANCHOR.needsNoHuman)}
      {lists.never.length > 0 ? (
        <SettingsRow
          label="Never run"
          description="Agents can't call these in any mode. The approval gate's form has no field for this list: change it with configuration::set on its entry."
          meta={count(lists.never)}
          layout="stacked"
          control={
            <ul className="flex flex-col gap-1 font-mono text-xs text-ink">
              {[...new Set(lists.never)].map((entry) => (
                <li key={entry} className="break-all">
                  {entry}
                </li>
              ))}
            </ul>
          }
        />
      ) : null}
      {askingWins(lists) ? (
        <li className="py-3 text-sm leading-5">
          <AskingWins lists={lists} />
        </li>
      ) : null}
      {noticeRow}
      {(['always_ask', 'needs_no_human'] as const).map((list) => (
        <GateListDialog
          key={list}
          list={list}
          open={open === list}
          onClose={() => setOpen(null)}
          lists={lists}
          functions={functions}
          state={state}
        />
      ))}
    </>
  )
}
