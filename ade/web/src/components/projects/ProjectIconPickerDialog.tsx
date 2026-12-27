/*
 * T3 Code's project icon picker (`ProjectIconPickerDialog.tsx`) on this
 * console's parts: symbols and letters in the project's colour, emojis and a
 * picture from a file. T3's colour list is left out, since a project has its
 * colour already.
 *
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import {
  createElement,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { ScrollArea } from '@/components/shadcn/scroll-area'
import { SegmentedControl } from '@/components/ui/ModeToggle'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import type {
  ProjectIconKind,
  ProjectIconValue,
  ProjectIconWrite,
} from '@/lib/backend/project-icon'
import { errText } from '@/lib/errors'
import {
  filterProjectIconNames,
  firstEmoji,
  iconLabel,
  PROJECT_EMOJI_CATEGORIES,
  PROJECT_EMOJIS,
  PROJECT_ICON_CATEGORIES,
  projectSymbol,
} from '@/lib/project-icon-options'
import { PICTURE_ACCEPT, projectPictureFrom } from '@/lib/project-icon-picture'
import { projectLetters, projectMonogram } from '@/lib/project-monogram'
import { cn } from '@/lib/utils'
import { type IconProject, ProjectIconPreview } from './ProjectIcon'
import { ProjectLettersPane } from './ProjectLettersPane'

const DEFAULT_ICON = 'code'
const OPTION_CLASS_NAME =
  'flex size-9 items-center justify-center rounded-md text-muted-foreground hover:bg-surface-hover hover:text-foreground pointer-coarse:size-11'
const SELECTED_OPTION_CLASS_NAME =
  'bg-surface-selected ring-1 ring-inset ring-border'
const GRID_CLASS_NAME = 'flex flex-wrap gap-0.5'

/** The kinds with a tab; the plain folder is a button beside the picker's. */
export type ProjectIconMode = Exclude<ProjectIconKind, 'folder'>

const MODE_LABELS: Record<ProjectIconMode, string> = {
  symbol: 'Symbols',
  emoji: 'Emoji',
  letters: 'Letters',
  picture: 'Picture',
}

export interface ProjectIconDraft {
  readonly mode: ProjectIconMode
  readonly iconName: string
  readonly emoji: string
  readonly letters: string
  /** A picture picked here; the stored one's bytes are not in the draft. */
  readonly picture: string | null
}

/** What the dialog has now: the stored icon, or one picked and not saved. */
export type CurrentProjectIcon = ProjectIconValue | ProjectIconWrite | undefined

export function initialProjectIconDraft(
  current: CurrentProjectIcon,
  kinds: readonly ProjectIconMode[],
  name: string,
): ProjectIconDraft {
  return {
    mode: kinds.find((kind) => kind === current?.kind) ?? kinds[0],
    iconName: current?.kind === 'symbol' ? current.name : DEFAULT_ICON,
    emoji: current?.kind === 'emoji' ? current.emoji : '💻',
    letters: current?.kind === 'letters' ? current.text : projectMonogram(name),
    picture:
      current?.kind === 'picture' && 'data' in current ? current.data : null,
  }
}

/** Null while the emoji or the letters are none yet, or no picture is picked. */
export function projectIconFromDraft(
  draft: ProjectIconDraft,
): ProjectIconWrite | null {
  if (draft.mode === 'symbol') return { kind: 'symbol', name: draft.iconName }
  if (draft.mode === 'emoji') {
    const emoji = firstEmoji(draft.emoji)
    return emoji ? { kind: 'emoji', emoji } : null
  }
  if (draft.mode === 'letters') {
    const text = projectLetters(draft.letters)
    return text ? { kind: 'letters', text } : null
  }
  return draft.picture ? { kind: 'picture', data: draft.picture } : null
}

function PickerIcon({ name }: { name: string }) {
  const icon = projectSymbol(name)
  return icon ? createElement(icon, { className: 'size-4.5' }) : null
}

function PickerSectionLabel({ children }: { children: ReactNode }) {
  return (
    <div className="mb-1.5 text-xs font-medium text-muted-foreground">
      {children}
    </div>
  )
}

function IconGrid({
  names,
  selected,
  onSelect,
}: {
  readonly names: ReadonlyArray<string>
  readonly selected: string
  readonly onSelect: (name: string) => void
}) {
  return (
    <div className={GRID_CLASS_NAME}>
      {names.map((name) => (
        <Pressable
          key={name}
          aria-label={iconLabel(name)}
          aria-pressed={selected === name}
          className={cn(
            OPTION_CLASS_NAME,
            selected === name && [
              SELECTED_OPTION_CLASS_NAME,
              'text-foreground',
            ],
          )}
          onClick={() => onSelect(name)}
        >
          <PickerIcon name={name} />
        </Pressable>
      ))}
    </div>
  )
}

function SymbolPane({
  draft,
  onDraftChange,
}: {
  readonly draft: ProjectIconDraft
  readonly onDraftChange: (draft: ProjectIconDraft) => void
}) {
  const [query, setQuery] = useState('')
  const matches = filterProjectIconNames(query)
  const select = (iconName: string) => onDraftChange({ ...draft, iconName })
  // An icon outside the sections stays visible at the top.
  const current =
    projectSymbol(draft.iconName) && !matches.includes(draft.iconName)
      ? [draft.iconName]
      : []

  return (
    <div className="flex flex-col gap-3">
      <SearchField
        value={query}
        onChange={setQuery}
        aria-label="Search symbols"
        placeholder="Search symbols"
        autoComplete="off"
      />
      {/* A fixed height keeps the centred dialog still as results change. */}
      <ScrollArea className="h-64">
        <div className="flex flex-col gap-3 p-0.5">
          {query.trim() ? (
            matches.length > 0 ? (
              <IconGrid
                names={matches}
                selected={draft.iconName}
                onSelect={select}
              />
            ) : (
              <p className="py-10 text-center text-sm text-muted-foreground">
                No symbols found.
              </p>
            )
          ) : (
            <>
              {current.length > 0 ? (
                <section aria-label="Current">
                  <PickerSectionLabel>Current</PickerSectionLabel>
                  <IconGrid
                    names={current}
                    selected={draft.iconName}
                    onSelect={select}
                  />
                </section>
              ) : null}
              {PROJECT_ICON_CATEGORIES.map((category) => (
                <section key={category.label} aria-label={category.label}>
                  <PickerSectionLabel>{category.label}</PickerSectionLabel>
                  <IconGrid
                    names={category.icons}
                    selected={draft.iconName}
                    onSelect={select}
                  />
                </section>
              ))}
            </>
          )}
        </div>
      </ScrollArea>
    </div>
  )
}

function EmojiPane({
  draft,
  pickedEmoji,
  onDraftChange,
  onPickedEmojiChange,
  onKeyDown,
}: {
  readonly draft: ProjectIconDraft
  readonly pickedEmoji: string
  readonly onDraftChange: (draft: ProjectIconDraft) => void
  readonly onPickedEmojiChange: (emoji: string) => void
  readonly onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => void
}) {
  const [customEmoji, setCustomEmoji] = useState(
    PROJECT_EMOJIS.some((option) => option.emoji === draft.emoji)
      ? ''
      : draft.emoji,
  )
  return (
    <div className="flex flex-col gap-3">
      <ScrollArea className="h-56">
        <div className="flex flex-col gap-3 p-0.5">
          {PROJECT_EMOJI_CATEGORIES.map((category) => (
            <section key={category.label} aria-label={category.label}>
              <PickerSectionLabel>{category.label}</PickerSectionLabel>
              <div className={GRID_CLASS_NAME}>
                {category.emojis.map((option) => (
                  <Pressable
                    key={option.emoji}
                    aria-label={option.label}
                    aria-pressed={draft.emoji === option.emoji}
                    className={cn(
                      OPTION_CLASS_NAME,
                      'text-xl',
                      draft.emoji === option.emoji &&
                        SELECTED_OPTION_CLASS_NAME,
                    )}
                    onClick={() => {
                      setCustomEmoji('')
                      onPickedEmojiChange(option.emoji)
                      onDraftChange({ ...draft, emoji: option.emoji })
                    }}
                  >
                    {option.emoji}
                  </Pressable>
                ))}
              </div>
            </section>
          ))}
        </div>
      </ScrollArea>
      <div>
        <PickerSectionLabel>Or paste any emoji</PickerSectionLabel>
        <Input
          value={customEmoji}
          aria-label="Custom emoji"
          placeholder="Paste an emoji"
          aria-invalid={
            customEmoji.trim() !== '' && firstEmoji(customEmoji) === null
          }
          autoComplete="off"
          onChange={(event) => {
            const value = event.currentTarget.value
            setCustomEmoji(value)
            onDraftChange({
              ...draft,
              emoji: value.trim() ? (firstEmoji(value) ?? value) : pickedEmoji,
            })
          }}
          onKeyDown={onKeyDown}
        />
      </div>
    </div>
  )
}

function PicturePane({
  onPicture,
  read,
}: {
  readonly onPicture: (data: string) => void
  readonly read: (file: File) => Promise<string>
}) {
  const input = useRef<HTMLInputElement>(null)
  // Only the file picked last counts, however long an earlier one takes.
  const latest = useRef(0)
  // Nor one that is still read when another tab is open.
  useEffect(
    () => () => {
      latest.current += 1
    },
    [],
  )
  const [error, setError] = useState<string | null>(null)
  const pick = async (file: File) => {
    const mine = ++latest.current
    setError(null)
    try {
      const data = await read(file)
      if (mine === latest.current) onPicture(data)
    } catch (err) {
      if (mine === latest.current) setError(errText(err))
    }
  }
  return (
    <div className="flex flex-col items-start gap-2">
      <Button
        type="button"
        variant="secondary"
        onClick={() => input.current?.click()}
      >
        Choose a file
      </Button>
      <input
        ref={input}
        type="file"
        accept={PICTURE_ACCEPT}
        aria-label="Picture file"
        className="hidden"
        onChange={(event) => {
          const file = event.currentTarget.files?.[0]
          // The same file can be picked again after a mistake.
          event.currentTarget.value = ''
          if (file) void pick(file)
        }}
      />
      <p className="text-xs text-muted-foreground">
        PNG, JPEG, WebP or SVG. It is made small and kept with the project.
      </p>
      {error ? (
        <p role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}

export interface ProjectIconPickerDialogProps {
  readonly project: IconProject
  /** Picked before and not saved yet. */
  readonly picked?: ProjectIconWrite
  /** What the harness takes; at least one. */
  readonly kinds: readonly ProjectIconMode[]
  readonly open: boolean
  readonly onOpenChange: (open: boolean) => void
  readonly onSelect: (icon: ProjectIconWrite) => void
  /** Turns a file into the stored picture; tests replace it. */
  readonly readPicture?: (file: File) => Promise<string>
}

export function ProjectIconPickerDialog(props: ProjectIconPickerDialogProps) {
  return (
    <Dialog open={props.open} onOpenChange={props.onOpenChange}>
      <DialogContent className="flex max-h-[calc(100dvh-2rem)] flex-col [--dialog-max-width:32rem]">
        {/* The popup mounts per open, so the draft below starts from the icon shown each time. */}
        <ProjectIconPickerBody {...props} />
      </DialogContent>
    </Dialog>
  )
}

function ProjectIconPickerBody({
  project,
  picked,
  kinds,
  onOpenChange,
  onSelect,
  readPicture = projectPictureFrom,
}: ProjectIconPickerDialogProps) {
  const [draft, setDraft] = useState(() =>
    initialProjectIconDraft(picked ?? project.icon, kinds, project.name),
  )
  // Emptying the custom emoji box falls back to the grid pick. It lives here, not in
  // EmojiPane, because the pane remounts on every tab switch.
  const [pickedEmoji, setPickedEmoji] = useState(() =>
    PROJECT_EMOJIS.some((option) => option.emoji === draft.emoji)
      ? draft.emoji
      : '',
  )
  const icon = projectIconFromDraft(draft)
  const close = () => onOpenChange(false)
  const save = () => {
    if (!icon) return
    onSelect(icon)
    close()
  }
  const saveOnEnter = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key !== 'Enter' || event.repeat || event.nativeEvent.isComposing)
      return
    event.preventDefault()
    save()
  }

  return (
    <>
      <DialogHeader>
        <DialogTitle>Choose project icon</DialogTitle>
        <DialogDescription>
          It stands for the project wherever the project is shown.
        </DialogDescription>
      </DialogHeader>
      {/* On a short screen this part scrolls, and the buttons stay in sight. */}
      <div className="-mx-4 -mb-1 flex min-h-0 flex-col gap-4 overflow-y-auto px-4 pb-1">
        <div className="flex shrink-0 items-center gap-3 rounded-lg border border-border bg-muted/40 p-3">
          <span className="flex size-11 shrink-0 items-center justify-center rounded-lg border border-border bg-background">
            <ProjectIconPreview
              project={project}
              picked={icon ?? picked}
              size="swatch"
            />
          </span>
          <div className="min-w-0">
            <div className="truncate text-sm font-medium">{project.name}</div>
            <div className="truncate text-xs text-muted-foreground">
              {projectIconName(icon ?? picked ?? project.icon)}
            </div>
          </div>
        </div>
        <SegmentedControl
          aria-label="Icon type"
          variant="radio"
          value={draft.mode}
          onChange={(mode) => setDraft({ ...draft, mode })}
          options={kinds.map((kind) => ({
            value: kind,
            label: MODE_LABELS[kind],
          }))}
        />
        {draft.mode === 'symbol' ? (
          <SymbolPane draft={draft} onDraftChange={setDraft} />
        ) : draft.mode === 'emoji' ? (
          <EmojiPane
            draft={draft}
            pickedEmoji={pickedEmoji}
            onDraftChange={setDraft}
            onPickedEmojiChange={setPickedEmoji}
            onKeyDown={saveOnEnter}
          />
        ) : draft.mode === 'letters' ? (
          <ProjectLettersPane
            letters={draft.letters}
            onLettersChange={(letters) => setDraft({ ...draft, letters })}
            onKeyDown={saveOnEnter}
          />
        ) : (
          <PicturePane
            read={readPicture}
            onPicture={(picture) => setDraft((now) => ({ ...now, picture }))}
          />
        )}
      </div>
      <DialogFooter>
        <Button type="button" variant="secondary" onClick={close}>
          Cancel
        </Button>
        <Button type="button" onClick={save} disabled={!icon}>
          Use icon
        </Button>
      </DialogFooter>
    </>
  )
}

/** An icon in words, beside its drawing. */
export function projectIconName(icon: CurrentProjectIcon): string {
  switch (icon?.kind) {
    case 'emoji':
      return `Emoji ${icon.emoji}`
    case 'symbol':
      return iconLabel(icon.name)
    case 'letters':
      return `Letters ${icon.text}`
    case 'picture':
      return 'Picture'
    case 'folder':
      return 'Only the colour'
    default:
      return 'Automatic'
  }
}
