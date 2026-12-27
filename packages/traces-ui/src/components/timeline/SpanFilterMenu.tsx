/**
 * The trace views' span filter: a funnel button that opens a menu (on
 * hover as well as click/keyboard — hover is sugar, not the only path).
 * Three sections: "Workers" hides a worker's own spans, "Spans" hides one
 * span group, and "Internal" toggles the call-site-tagged plumbing families
 * (`iii.tag.hidden` — hidden by DEFAULT, so entries start unchecked). Each
 * entry is a checkbox that is checked while its spans SHOW, so a screen
 * reader's "checked" means what it says. All
 * list entries most-populated first. Hiding removes ONLY the matched spans
 * — their children stay visible, re-attached to the hidden span's parent
 * (see `spanVisibility.ts`). Built on the shadcn dropdown-menu (Base UI),
 * whose trigger opens on hover natively and whose checkbox items can stay
 * open across toggles.
 */

import { Funnel } from '@iii-workers/icons'
import { Button } from '../../ui/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../../ui/shadcn/dropdown-menu'
import { cn } from '../../ui/utils'
import { MiddleTruncate } from '../MiddleTruncate'
import type { SpanGroup } from './spanVisibility'

interface FilterSectionProps {
  label: string
  /** Menu entries, already ranked (see `deriveSpanGroups`). */
  groups: readonly SpanGroup[]
  /** Group keys currently hidden — rendered as unchecked items. */
  hiddenKeys: ReadonlySet<string>
  /** Group keys hidden with their worker: unchecked and disabled, since
   *  ticking them can't bring them back while the worker is hidden. */
  coveredKeys?: ReadonlySet<string>
  onToggle: (key: string) => void
}

function FilterSection({
  label,
  groups,
  hiddenKeys,
  coveredKeys,
  onToggle,
}: FilterSectionProps) {
  if (groups.length === 0) return null
  return (
    <DropdownMenuGroup>
      <DropdownMenuLabel>{label}</DropdownMenuLabel>
      {groups.map((group) => {
        const covered = coveredKeys?.has(group.key) ?? false
        const hidden = covered || hiddenKeys.has(group.key)
        return (
          <DropdownMenuCheckboxItem
            key={group.key}
            checked={!hidden}
            disabled={covered}
            onCheckedChange={() => onToggle(group.key)}
            // Keep the menu open across toggles — filtering is multi-select.
            closeOnClick={false}
            title={
              covered
                ? 'Hidden with its worker. Show the worker to show these spans.'
                : hidden
                  ? `Show ${group.key} spans`
                  : `Hide ${group.key} spans. Their children stay, attached to the parent.`
            }
            className={cn(hidden && 'text-muted-foreground')}
          >
            {/* Middle truncation keeps the distinguishing tail: two long
                names sharing a prefix (github::webhooks::process and
                ::receive) still read apart. */}
            <MiddleTruncate
              text={group.key}
              title={group.key}
              className="min-w-0 flex-1 font-mono"
            />
            <span className="ml-3 shrink-0 font-mono text-xs text-muted-foreground tabular-nums">
              {group.count.toLocaleString()}
            </span>
          </DropdownMenuCheckboxItem>
        )
      })}
    </DropdownMenuGroup>
  )
}

export interface SpanFilterMenuProps {
  /** Span-group entries, already ranked (see `deriveSpanGroups`). */
  groups: readonly SpanGroup[]
  /** Worker entries, already ranked (`deriveSpanGroups` + `workerGroupKey`). */
  workerGroups: readonly SpanGroup[]
  /** Internal-family entries (`iii.tag.hidden` values), already ranked.
   *  Hidden by DEFAULT — an entry renders unchecked only when its family
   *  is in `shownInternalKeys`. */
  internalGroups?: readonly SpanGroup[]
  /** Span-group keys currently hidden. */
  hiddenKeys: ReadonlySet<string>
  /** Span groups whose every span belongs to a hidden worker. */
  coveredKeys?: ReadonlySet<string>
  /** Worker names currently hidden. */
  hiddenWorkerKeys: ReadonlySet<string>
  /** Internal families the user revealed. */
  shownInternalKeys?: ReadonlySet<string>
  /** Spans removed from the view right now (badge on the funnel). */
  hiddenSpanCount: number
  onToggle: (key: string) => void
  onToggleWorker: (key: string) => void
  onToggleInternal?: (family: string) => void
  onClear: () => void
  className?: string
}

export function SpanFilterMenu({
  groups,
  workerGroups,
  internalGroups = [],
  hiddenKeys,
  coveredKeys,
  hiddenWorkerKeys,
  shownInternalKeys,
  hiddenSpanCount,
  onToggle,
  onToggleWorker,
  onToggleInternal,
  onClear,
  className,
}: SpanFilterMenuProps) {
  // Internal families are hidden unless explicitly shown — derive the
  // checked (hidden) set for the section.
  const hiddenInternalKeys = new Set(
    internalGroups
      .map((g) => g.key)
      .filter((key) => !(shownInternalKeys?.has(key) ?? false)),
  )

  const filtering = hiddenSpanCount > 0
  const anyHidden =
    hiddenKeys.size > 0 ||
    hiddenWorkerKeys.size > 0 ||
    hiddenInternalKeys.size > 0
  // The button stays while there is nothing to list (the first read, a
  // quiet minute), so the header doesn't shift when spans arrive.
  const empty =
    groups.length === 0 &&
    workerGroups.length === 0 &&
    internalGroups.length === 0

  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger
        openOnHover
        delay={120}
        render={
          <Button
            type="button"
            variant={filtering ? 'secondary' : 'ghost'}
            size="xs"
            aria-label={
              filtering
                ? `Filter spans, ${hiddenSpanCount.toLocaleString()} hidden`
                : 'Filter spans'
            }
            title={
              filtering
                ? `${hiddenSpanCount.toLocaleString()} spans hidden by the filter`
                : 'Hide workers or span groups'
            }
            className={cn('gap-1 px-1.5 font-mono tabular-nums', className)}
          />
        }
      >
        <Funnel className="size-4" aria-hidden />
        {filtering ? <span>{hiddenSpanCount.toLocaleString()}</span> : null}
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        // As tall as the room below the trigger allows (Base UI's
        // --available-height), so the last rows and "Show all spans" are
        // never cut off; wide enough for most span names whole.
        className="max-h-[min(28rem,var(--available-height))] w-80 overflow-y-auto overscroll-contain rounded-lg"
      >
        {empty && (
          <DropdownMenuGroup>
            <DropdownMenuLabel>No spans in the last minute</DropdownMenuLabel>
          </DropdownMenuGroup>
        )}
        <FilterSection
          label="Workers"
          groups={workerGroups}
          hiddenKeys={hiddenWorkerKeys}
          onToggle={onToggleWorker}
        />
        {workerGroups.length > 0 && groups.length > 0 && (
          <DropdownMenuSeparator />
        )}
        <FilterSection
          label="Spans"
          groups={groups}
          hiddenKeys={hiddenKeys}
          coveredKeys={coveredKeys}
          onToggle={onToggle}
        />
        {internalGroups.length > 0 &&
          onToggleInternal &&
          (workerGroups.length > 0 || groups.length > 0) && (
            <DropdownMenuSeparator />
          )}
        {onToggleInternal && (
          <FilterSection
            label="Internal"
            groups={internalGroups}
            hiddenKeys={hiddenInternalKeys}
            onToggle={onToggleInternal}
          />
        )}
        {anyHidden && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem closeOnClick={false} onClick={onClear}>
              Show all spans
            </DropdownMenuItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
