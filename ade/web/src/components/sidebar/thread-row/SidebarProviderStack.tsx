/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a provider is a harness, drawn by `HarnessMark`. No account
 * badge: a chat's harness has one mark whichever account it runs on.
 */
import { HarnessMark } from '@/components/chat/HarnessMark'
import type { HarnessEntry } from '@/lib/harnesses'
import {
  resolveThreadProviderStack,
  type SidebarThreadSummary,
} from './threadStatus'

/** What a row needs of a harness: its name and its mark. */
export type SidebarProviderEntry = Pick<
  HarnessEntry,
  'id' | 'name' | 'mark' | 'icon_svg'
>

/** The harness that runs the thread, where the list knows it. */
export const currentProvider = (
  thread: SidebarThreadSummary,
  providerEntryByInstanceId: ReadonlyMap<string, SidebarProviderEntry>,
) =>
  providerEntryByInstanceId.get(resolveThreadProviderStack(thread).at(-1) ?? '')

export function SidebarProviderStack({
  thread,
  providerEntryByInstanceId,
}: {
  thread: SidebarThreadSummary
  providerEntryByInstanceId: ReadonlyMap<string, SidebarProviderEntry>
}) {
  const stack = resolveThreadProviderStack(thread)
  const current = currentProvider(thread, providerEntryByInstanceId)
  if (current === undefined) return null
  return (
    <span className="inline-flex shrink-0 items-center text-ink">
      {stack.slice(0, -1).map((instanceId) => {
        const entry = providerEntryByInstanceId.get(instanceId)
        if (entry === undefined) return null
        return (
          <span
            key={instanceId}
            data-earlier-harness={instanceId}
            // The next icon overlaps this one, which is cut out around it (thread-row.css).
            className="thread-row__earlier-provider inline-flex opacity-35 grayscale"
          >
            <HarnessMark harness={entry} />
          </span>
        )
      })}
      <span className="inline-flex opacity-60">
        <HarnessMark harness={current} />
      </span>
    </span>
  )
}
