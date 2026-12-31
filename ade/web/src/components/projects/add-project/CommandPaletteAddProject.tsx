/**
 * Small parts of the "Add project" screen.
 *
 * Taken from T3 Code (apps/web/src/components/CommandPaletteAddProject.tsx and
 * ui/picker-row-content.tsx at 5a09406d4c,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 *
 * iii: without T3's picker for the host a new project is published to; the
 * console has nothing that publishes one yet.
 */
import { FolderGit2, Link } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { Button } from '@/components/shadcn/button'
import { Kbd } from '@/components/ui/Kbd'
import { cn } from '@/lib/utils'
import {
  type AddProjectRemoteSource,
  addProjectRemoteSourceLabel,
} from './operations'
import { ITEM_ICON_CLASS } from './palette-logic'

export function remoteProjectSourceIcon(
  source: AddProjectRemoteSource,
  className: string,
): ReactNode {
  if (source === 'url') return <Link aria-hidden className={className} />
  return (
    <ProviderIcon
      providerId={source}
      label={addProjectRemoteSourceLabel(source)}
    />
  )
}

/** The input's trailing submit button for the add-project, clone, and new-project flows. */
export function CommandPaletteSubmitButton(props: {
  readonly id: string
  readonly label: string
  readonly shortcutLabel: string
  readonly ariaLabel: string
  readonly disabled: boolean
  readonly onSubmit: () => void
  /** For a finger: as high as one, and without the key. */
  readonly phone: boolean
}) {
  return (
    <Button
      id={props.id}
      variant="outline"
      size={props.phone ? 'touch' : 'xs'}
      className="shrink-0"
      aria-label={props.ariaLabel}
      title={props.ariaLabel}
      disabled={props.disabled}
      // The field keeps the caret, and a phone its keyboard.
      onMouseDown={(event) => event.preventDefault()}
      onClick={props.onSubmit}
    >
      <span>{props.label}</span>
      {props.phone ? null : (
        <span aria-hidden className="pointer-events-none flex gap-0.5">
          {props.shortcutLabel.split(' ').map((key) => (
            <Kbd key={key}>{key}</Kbd>
          ))}
        </span>
      )}
    </Button>
  )
}

/** A row's icon, its name, and what there is to say, beside it or under it. */
export function PickerRowContent(props: {
  readonly icon: ReactNode
  readonly title: ReactNode
  readonly description?: ReactNode
  readonly phone?: boolean
  /** The description is in the same line as the title. */
  readonly beside?: boolean
}) {
  return (
    <>
      <span className="flex size-4 shrink-0 items-center justify-center">
        {props.icon}
      </span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span
          className={cn(
            'flex min-w-0 items-baseline gap-2 text-foreground',
            props.phone ? 'text-base' : 'text-sm',
          )}
        >
          {props.title}
          {props.beside && props.description ? (
            <span className="max-w-[45%] min-w-0 shrink-0 truncate text-xs text-muted-foreground">
              {props.description}
            </span>
          ) : null}
        </span>
        {props.description && !props.beside ? (
          <span className="min-w-0 text-xs text-muted-foreground">
            {props.description}
          </span>
        ) : null}
      </span>
    </>
  )
}

export function NewProjectSummary(props: {
  readonly name: string
  readonly pathPreview: string
  readonly projectsRoot: string
}) {
  return (
    <div className="shrink-0 p-1.5 pb-0">
      <div className="flex min-h-11 items-center gap-3 px-2.5 py-1.5">
        <PickerRowContent
          icon={<FolderGit2 aria-hidden className={ITEM_ICON_CLASS} />}
          title={
            <span className="truncate" dir="auto">
              {props.name.length > 0 ? props.name : 'New project'}
            </span>
          }
          description={
            <span className="[overflow-wrap:anywhere]">
              {props.name.length > 0
                ? `Creates ${props.pathPreview}`
                : `Goes in ${props.projectsRoot}`}
            </span>
          }
        />
      </div>
    </div>
  )
}

export function RemoteRepositorySummary(props: {
  readonly source: AddProjectRemoteSource
  readonly title: string
  readonly description: string
  /** iii: what the person has to know about the address. */
  readonly note?: string
}) {
  return (
    <div className="shrink-0 p-1.5 pb-0">
      <div className="px-2.5 pt-2 pb-1 text-xs font-medium text-muted-foreground">
        Repository
      </div>
      <div className="flex min-h-11 items-center gap-3 px-2.5 py-1.5">
        <PickerRowContent
          icon={remoteProjectSourceIcon(props.source, ITEM_ICON_CLASS)}
          title={
            <span dir="auto" className="truncate">
              {props.title}
            </span>
          }
          description={
            <span className="block truncate">{props.description}</span>
          }
        />
      </div>
      {props.note ? (
        <p role="status" className="px-2.5 pb-1 text-xs text-warn-strong">
          {props.note}
        </p>
      ) : null}
    </div>
  )
}
