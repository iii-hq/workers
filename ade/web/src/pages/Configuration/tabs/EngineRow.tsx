import {
  Ellipsis,
  Pencil,
  Pin,
  PinOff,
  RefreshCw,
  Server,
  SquareArrowOutUpRight,
  Trash2,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { MachineIcon } from '@/components/engine/MachineIcon'
import { Badge } from '@/components/shadcn/badge'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { Switch } from '@/components/shadcn/switch'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { IconButton } from '@/components/ui/IconButton'
import type { EngineProblem, EngineStatus } from '@/lib/engine-checks'
import {
  ENGINE_KIND_LABEL,
  type EngineChange,
  type EngineChoice,
} from '@/lib/engines'
import type { MapState } from '@/lib/engines-map'
import {
  detectedMachine,
  isMachineKind,
  MACHINE_KIND_LABEL,
  MACHINE_KINDS,
} from '@/lib/machine-kind'
import { cn } from '@/lib/utils'

/*
 * After T3 Code's `EnvironmentRow`, `SavedBackendListRow` and
 * `EnvironmentIconMenu` (`apps/web/src/components/settings`): the same row,
 * order of controls and menu. Its page is connected to every machine at once
 * and this one to a single engine, so a row also has "Open".
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */

export interface RowState {
  text: string
  failed?: boolean
  /** What went wrong, in a sentence. */
  message?: string
  /** The field that most likely puts it right. */
  fix?: 'address' | 'token'
}

const PROBLEM: Record<EngineProblem['phase'], Omit<RowState, 'message'>> = {
  insecure: { text: 'Can’t be opened from here', failed: true, fix: 'address' },
  unreachable: { text: 'Not answering', failed: true, fix: 'address' },
  closed: { text: 'Closed the connection', failed: true, fix: 'token' },
  refused: { text: 'Sign-in refused', failed: true, fix: 'token' },
  gone: { text: 'Deleted in iii Cloud', failed: true },
  broken: { text: 'Failed', failed: true },
  unknown: { text: 'Not checked' },
}

/** An engine's state in a word or two, from its last check. */
export function rowState(
  choice: Pick<EngineChoice, 'home' | 'saved'>,
  status: EngineStatus | undefined,
): RowState {
  if (choice.saved?.off) return { text: 'Switched off' }
  if (!status) return { text: 'Not checked' }
  switch (status.phase) {
    case 'checking':
      // What was wrong stays under it, so the row doesn't fold and unfold.
      return {
        text: 'Checking…',
        message: status.before?.message,
        fix: status.before && PROBLEM[status.before.phase].fix,
      }
    case 'reachable':
      return { text: 'Reachable' }
    case 'down':
      return { text: status.label }
    case 'closed':
    case 'refused':
      // This ADE's worker signs in to its engine, not the person.
      if (choice.home)
        return { ...PROBLEM.unreachable, message: status.message }
      break
  }
  return { ...PROBLEM[status.phase], message: status.message }
}

/** Whether its last answer was no use, also while it is asked again. */
export function hasFailed(status: EngineStatus | undefined): boolean {
  if (!status) return false
  const problem = status.phase === 'checking' ? status.before : status
  return problem !== undefined && mapState(problem) === 'failed'
}

/** The same state, as the map draws it. */
export function mapState(status: EngineStatus | undefined): MapState {
  if (!status) return 'idle'
  switch (status.phase) {
    case 'reachable':
    case 'checking':
      return status.phase
    case 'down':
    case 'unknown':
      return 'idle'
    default:
      return 'failed'
  }
}

function IconMenu({
  choice,
  onChange,
}: {
  choice: EngineChoice
  onChange: (change: EngineChange) => void
}) {
  const detected = detectedMachine(choice.kind)
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>
        <MachineIcon kind={choice.icon} />
        Icon
      </DropdownMenuSubTrigger>
      <DropdownMenuSubContent>
        <DropdownMenuRadioGroup
          value={choice.icon}
          onValueChange={(next) => {
            if (!isMachineKind(next)) return
            // The detected one is no choice: it follows the address.
            onChange({ icon: next === detected ? null : next })
          }}
        >
          {MACHINE_KINDS.map((kind) => (
            <DropdownMenuRadioItem key={kind} value={kind}>
              <MachineIcon kind={kind} />
              <span className="min-w-0 flex-1 truncate">
                {MACHINE_KIND_LABEL[kind]}
              </span>
              {kind === detected ? (
                <span className="shrink-0 text-xs text-muted-foreground">
                  detected
                </span>
              ) : null}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}

export interface EngineRowProps {
  choice: EngineChoice
  /** This tab is on it. */
  current: boolean
  state: RowState
  /** This tab is still on it as it was before an edit. */
  onReload?: () => void
  onOpen: () => void
  onCheck: () => void
  onChange: (change: EngineChange) => void
  onRename: () => void
  onEdit: (field: 'address' | 'token') => void
  onRemove: () => void
}

/** One engine in Settings › Engines. */
export function EngineRow({
  choice,
  current,
  state,
  onReload,
  onOpen,
  onCheck,
  onChange,
  onRename,
  onEdit,
  onRemove,
}: EngineRowProps) {
  const { name, saved, home } = choice
  const off = saved?.off === true
  const pinned = saved?.pinned === true
  // An iii Cloud computer's address is iii Cloud's.
  const editable = saved !== undefined && !saved.cloud
  const canOpen = !current && !off
  const pinLabel = pinned ? 'Unpin' : 'Pin'
  // The engine in use stays on, but one that is off can always go on.
  const held = current && !off
  const switchLabel = held
    ? 'This tab is on it'
    : off
      ? 'Switch on'
      : 'Switch off'

  let help: ReactNode = null
  if (state.message && (onReload || !current) && !off) {
    const fix = editable && !current ? state.fix : undefined
    help = (
      <div className="col-span-2 col-start-2 mt-2 flex min-w-0 flex-col items-start gap-2">
        <p className="text-sm text-pretty text-muted-foreground wrap-anywhere">
          {state.message}
        </p>
        <div className="flex flex-wrap gap-2">
          <Button
            type="button"
            variant="secondary"
            size="sm"
            onClick={onReload ?? onCheck}
          >
            {onReload ? 'Reload' : 'Try again'}
          </Button>
          {fix ? (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              onClick={() => onEdit(fix)}
            >
              {fix === 'token' ? 'Change access token' : 'Edit address'}
            </Button>
          ) : null}
        </div>
      </div>
    )
  }

  return (
    <li
      data-engine={choice.id}
      className="group/engine-row @container min-w-0 py-3"
    >
      <div className="grid min-h-10 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-3">
        <MachineIcon
          kind={choice.icon}
          className={cn('size-4 text-muted-foreground', off && 'opacity-60')}
        />
        <div className={cn('min-w-0', off && 'opacity-60')}>
          <p className="flex min-w-0 items-center gap-2 text-sm font-medium text-foreground">
            <span dir="auto" className="truncate" title={name}>
              {name}
            </span>
            {current ? <Badge variant="secondary">This tab</Badge> : null}
          </p>
          {/* The address gives way, never the state; on a phone each has a line. */}
          <p className="flex min-w-0 flex-col text-xs text-muted-foreground @[30rem]:flex-row">
            <span className="truncate tabular-nums" title={choice.address}>
              {ENGINE_KIND_LABEL[choice.kind]} · {choice.address}
            </span>
            <span className="hidden shrink-0 whitespace-pre @[30rem]:inline">
              {' · '}
            </span>
            <span
              data-engine-state
              className={cn('shrink-0', state.failed && 'text-destructive-ink')}
            >
              {state.text}
            </span>
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {canOpen ? (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              aria-label={`Open ${name}`}
              className="mr-1 hidden @[30rem]:inline-flex"
              onClick={onOpen}
            >
              Open
            </Button>
          ) : null}
          {home ? null : (
            <span className="hidden @[30rem]:inline-flex">
              <IconButton
                label={`${pinLabel} ${name}`}
                tooltip={pinLabel}
                size="sm"
                onClick={() => onChange({ pinned: !pinned })}
              >
                {pinned ? <PinOff aria-hidden /> : <Pin aria-hidden />}
              </IconButton>
            </span>
          )}
          {home ? null : (
            <Tooltip>
              <TooltipTrigger
                // A switch that is off limits still says why.
                render={<span className="inline-flex" />}
              >
                <Switch
                  checked={!off}
                  disabled={held}
                  aria-label={
                    held ? `Use ${name}, this tab is on it` : `Use ${name}`
                  }
                  onCheckedChange={(on) => onChange({ off: !on })}
                />
              </TooltipTrigger>
              <TooltipContent>{switchLabel}</TooltipContent>
            </Tooltip>
          )}
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <IconButton
                  label={`More actions for ${name}`}
                  data-engine-more
                  tooltip={false}
                  size="sm"
                />
              }
            >
              <Ellipsis aria-hidden />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {canOpen ? (
                <DropdownMenuItem onClick={onOpen}>
                  <SquareArrowOutUpRight />
                  Open
                </DropdownMenuItem>
              ) : null}
              {home ? null : (
                <DropdownMenuItem onClick={() => onChange({ pinned: !pinned })}>
                  {pinned ? <PinOff /> : <Pin />}
                  {pinLabel}
                </DropdownMenuItem>
              )}
              <IconMenu choice={choice} onChange={onChange} />
              <DropdownMenuItem onClick={onRename}>
                <Pencil />
                Rename…
              </DropdownMenuItem>
              {editable ? (
                <DropdownMenuItem onClick={() => onEdit('address')}>
                  <Server />
                  Edit address…
                </DropdownMenuItem>
              ) : null}
              {canOpen ? (
                <DropdownMenuItem onClick={onCheck}>
                  <RefreshCw />
                  Check now
                </DropdownMenuItem>
              ) : null}
              {home ? null : (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem variant="destructive" onClick={onRemove}>
                    <Trash2 />
                    Remove…
                  </DropdownMenuItem>
                </>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        {help}
      </div>
    </li>
  )
}
