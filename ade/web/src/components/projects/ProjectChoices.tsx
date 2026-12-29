/**
 * The searchable list a new chat picks its project from.
 *
 * Taken from T3 Code (apps/web/src/components/CommandPaletteContent.tsx,
 * CommandPaletteResults.tsx and ui/command.tsx,
 * https://github.com/pingdotgg/t3code), changed for iii.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
 */
import { Autocomplete } from '@base-ui/react/autocomplete'
import { ArrowLeft, FolderPlus, FolderX, X } from '@iii-workers/icons'
import {
  type ClipboardEventHandler,
  type ReactNode,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import type { ProjectSource } from '@/components/projects/add-project/sources'
import { NEW_CHAT_PAGE } from '@/components/projects/new-chat-page'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { IconButton } from '@/components/ui/IconButton'
import { Kbd } from '@/components/ui/Kbd'
import { KeyHint } from '@/components/ui/KeyHint'
import { tildePath } from '@/lib/backend/projects'
import { bindingsFor, matchDigitIndex } from '@/lib/keybindings/registry'
import type { NewChatPlace } from '@/lib/new-chat-places'
import { projectSourceIcon, sourceToOpen } from '@/lib/palette/project-sources'
import type { ChoiceGroup } from '@/lib/project-choice-search'
import { cn } from '@/lib/utils'

interface ProjectChoicesProps {
  /** False while it fades out: then the caret belongs to the composer. */
  open: boolean
  groups: readonly ChoiceGroup<NewChatPlace>[]
  /** Something matches what was typed. Without a match Enter takes nothing. */
  matched: boolean
  query: string
  onQueryChange: (query: string) => void
  onChoose: (place: NewChatPlace) => void
  /** The ways to add a project that match what is typed. */
  sources: readonly ProjectSource[]
  /** The last row, whatever is typed; with a source, that one's row. */
  onAddProject: (source?: string) => void
  /** One step back, to the whole palette. */
  onBack: () => void
  /** What Escape does, for a finger. */
  onClose: () => void
  onPaste: ClipboardEventHandler<HTMLInputElement>
  /** A line under the field, read out when it changes. */
  status?: ReactNode
  /** What Escape does, in the footer. */
  escapeLabel: string
  /** Rows for a finger, and no keyboard until the field is tapped. */
  phone: boolean
}

export function ProjectChoices({
  open,
  groups,
  matched,
  query,
  onQueryChange,
  onChoose,
  sources,
  onAddProject,
  onBack,
  onClose,
  onPaste,
  status,
  escapeLabel,
  phone,
}: ProjectChoicesProps) {
  const inputRef = useRef<HTMLInputElement>(null)
  const closeRef = useRef<HTMLButtonElement>(null)
  // With no match only "No project" is left, and the list would light it: a
  // typing mistake and Enter must not start a chat without a project.
  const [reached, setReached] = useState(false)
  const lights = matched || reached
  // The first nine have a number, as in the palette's search.
  const numbered = groups
    .flatMap((group) => group.items)
    .filter((place) => place.kind !== 'none')
    .slice(0, 9)

  // The dialog moves focus a moment after it opens; letters typed until then
  // must not land in the composer behind it.
  useLayoutEffect(() => {
    // On a phone the field would bring up the keyboard; a button doesn't, and
    // the focus is still in the window. Enter there takes the marked project,
    // as it does in the field.
    if (phone) closeRef.current?.focus()
    else inputRef.current?.focus()
  }, [phone])

  const drawGroup = (group: ChoiceGroup<NewChatPlace>) => (
    <Autocomplete.Group key={group.value} items={group.items} className="pb-1">
      {group.label ? (
        <Autocomplete.GroupLabel className="px-2.5 pt-2 pb-1 text-xs font-medium text-muted-foreground">
          {group.label}
        </Autocomplete.GroupLabel>
      ) : null}
      <Autocomplete.Collection>
        {(place: NewChatPlace) => (
          <ChoiceRow
            key={place.id}
            place={place}
            number={phone ? 0 : numbered.indexOf(place) + 1}
            phone={phone}
            lights={lights}
            onChoose={onChoose}
          />
        )}
      </Autocomplete.Collection>
    </Autocomplete.Group>
  )

  return (
    <Autocomplete.Root
      autoHighlight="always"
      inline
      keepHighlight
      open
      mode="none"
      value={query}
      onValueChange={(next) => {
        setReached(false)
        onQueryChange(next)
      }}
    >
      <div
        className={cn(
          'flex h-14 shrink-0 items-center gap-1.5 border-b border-border pl-2',
          phone ? 'pr-1' : 'pr-3',
        )}
      >
        <IconButton
          label="Back to search"
          tooltip={false}
          size={phone ? 'touch' : 'sm'}
          onMouseDown={(event) => event.preventDefault()}
          onClick={onBack}
        >
          <ArrowLeft aria-hidden className="size-4" />
        </IconButton>
        <Autocomplete.Input
          ref={inputRef}
          aria-label={`${NEW_CHAT_PAGE} Search projects and folders`}
          placeholder={NEW_CHAT_PAGE}
          className="h-full min-w-0 flex-1 bg-transparent text-base text-foreground outline-none placeholder:text-ink-ghost"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          enterKeyHint="go"
          onPaste={onPaste}
          {...(lights ? {} : { 'aria-activedescendant': undefined })}
          onKeyDown={(event) => {
            // The keys of an IME that is still composing are its own.
            if (event.nativeEvent.isComposing || event.keyCode === 229) return
            const place = numbered[matchDigitIndex('palette.pick', event) ?? -1]
            if (place) {
              event.preventDefault()
              event.preventBaseUIHandler()
              onChoose(place)
              return
            }
            if (
              event.key === 'Backspace' &&
              query === '' &&
              !event.repeat &&
              !(event.ctrlKey || event.metaKey || event.altKey)
            ) {
              event.preventDefault()
              event.preventBaseUIHandler()
              onBack()
              return
            }
            if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
              setReached(true)
              // The first press only shows the row that is chosen already.
              if (!lights) {
                event.preventDefault()
                event.preventBaseUIHandler()
              }
            }
            if (event.key === 'Enter' && !lights) {
              event.preventDefault()
              event.preventBaseUIHandler()
            }
          }}
          onBlur={(event) => {
            // The new chat's composer asks for the caret as it mounts.
            if (
              open &&
              event.relatedTarget?.matches('[contenteditable="true"]')
            )
              event.currentTarget.focus()
          }}
        />
        {phone ? (
          <IconButton
            ref={closeRef}
            label={escapeLabel}
            tooltip={false}
            size="touch"
            onClick={onClose}
          >
            <X aria-hidden className="size-4" />
          </IconButton>
        ) : null}
      </div>
      <p
        role="status"
        className="shrink-0 px-4 not-empty:pt-2 text-xs text-muted-foreground"
      >
        {status}
      </p>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        {matched ? null : (
          <p className="px-4 pt-6 pb-4 text-center text-sm text-muted-foreground">
            No matching projects or folders.
          </p>
        )}
        <Autocomplete.List
          aria-label="Projects and folders"
          className="scroll-py-1.5 p-1.5"
        >
          {groups.filter(({ value }) => value !== 'none').map(drawGroup)}
          {sources.length > 0 ? (
            <Autocomplete.Group className="pb-1">
              <Autocomplete.GroupLabel className="px-2.5 pt-2 pb-1 text-xs font-medium text-muted-foreground">
                Add project
              </Autocomplete.GroupLabel>
              {sources.map((source) => (
                <Autocomplete.Item
                  key={source.id}
                  value={`add-project:${source.id}`}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => onAddProject(sourceToOpen(source))}
                  className={rowClass(lights, phone)}
                >
                  <RowText
                    icon={projectSourceIcon(source)}
                    title={source.title}
                    description={source.description}
                    phone={phone}
                  />
                </Autocomplete.Item>
              ))}
            </Autocomplete.Group>
          ) : null}
          {groups.filter(({ value }) => value === 'none').map(drawGroup)}
          <Autocomplete.Item
            value="add-project"
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => onAddProject()}
            className={rowClass(lights, phone)}
          >
            <RowText
              icon={
                <FolderPlus aria-hidden className="size-4 text-ink-faint" />
              }
              title="Add project"
              description="Open a folder or clone a repository"
              phone={phone}
            />
          </Autocomplete.Item>
        </Autocomplete.List>
      </div>
      {phone ? null : (
        <div className="flex h-10 shrink-0 items-center gap-4 border-t border-border bg-muted/80 px-4 text-xs text-muted-foreground">
          <Hint keys={['↑', '↓']}>Navigate</Hint>
          <Hint keys={['Enter']}>Select</Hint>
          <Hint keys={['Backspace']}>Search everything</Hint>
          <Hint keys={['Esc']}>{escapeLabel}</Hint>
        </div>
      )}
    </Autocomplete.Root>
  )
}

function Hint({
  keys,
  children,
}: {
  keys: readonly string[]
  children: ReactNode
}) {
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      {keys.map((key) => (
        <Kbd key={key}>{key}</Kbd>
      ))}
      <span className="truncate">{children}</span>
    </span>
  )
}

const rowClass = (lights: boolean, phone: boolean) =>
  cn(
    // The browser skips drawing the rows out of sight.
    'flex cursor-pointer select-none items-center gap-3 rounded-md px-2.5 py-1.5 outline-none [contain-intrinsic-size:auto_2.75rem] [content-visibility:auto]',
    lights ? 'data-highlighted:bg-surface-hover' : 'hover:bg-surface-hover',
    phone ? 'min-h-12' : 'min-h-11',
  )

function RowText({
  icon,
  title,
  description,
  phone,
}: {
  icon: ReactNode
  title: string
  description: string
  phone: boolean
}) {
  return (
    <>
      <span className="flex shrink-0 items-center">{icon}</span>
      <span className="flex min-w-0 flex-1 flex-col">
        <span
          className={cn(
            'truncate text-foreground',
            phone ? 'text-base' : 'text-sm',
          )}
        >
          {title}
        </span>
        <span className="truncate text-xs text-muted-foreground">
          {description}
        </span>
      </span>
    </>
  )
}

function ChoiceRow({
  place,
  number,
  phone,
  lights,
  onChoose,
}: {
  place: NewChatPlace
  /** The digit that takes it, 0 without one. */
  number: number
  phone: boolean
  /** The row Enter takes is shown as such. */
  lights: boolean
  onChoose: (place: NewChatPlace) => void
}) {
  return (
    <Autocomplete.Item
      value={place.id}
      // The field keeps the caret while the mouse picks a row.
      onMouseDown={(event) => event.preventDefault()}
      onClick={() => onChoose(place)}
      className={rowClass(lights, phone)}
    >
      <RowText
        icon={
          place.kind === 'none' ? (
            <FolderX aria-hidden className="size-4 text-ink-faint" />
          ) : (
            <ProjectDot color={place.color} />
          )
        }
        title={place.name}
        description={
          place.folders[0]
            ? tildePath(place.folders[0])
            : 'The chat isn’t part of a project'
        }
        phone={phone}
      />
      {number > 0 ? (
        <KeyHint
          binding={(bindingsFor('palette.pick')[0] ?? '').replace(
            /[1-9]$/,
            String(number),
          )}
          className="shrink-0"
        />
      ) : null}
    </Autocomplete.Item>
  )
}
