/**
 * From T3 Code (apps/web/src/components/ThreadGroupDialog.tsx and
 * ThreadGroupIconEditor.tsx at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the console's dialog and fields; one call changes a group
 * for all its chats, so nothing is left half done; letters or an emoji with a
 * project's colour, no drawn icons. Ungrouping has an undo and asks nothing.
 */
import {
  type FormEvent,
  type ReactNode,
  type RefObject,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react'
import { ProjectDot } from '@/components/projects/ProjectDot'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogFooter } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Label } from '@/components/shadcn/label'
import {
  FormDialogContent,
  FormDialogDescription,
  FormDialogTitle,
} from '@/components/ui/FormDialog'
import { Pressable } from '@/components/ui/Pressable'
import { PROJECT_COLORS } from '@/lib/backend/projects'
import {
  CHAT_GROUP_NAME_MAX,
  type ChatGroup,
  type ChatGroupLook,
  chatGroupIcon,
  chatGroupName,
  groupErrorText,
  groupNamed,
  NAME_TAKEN,
} from '@/lib/chat-groups'
import { cn } from '@/lib/utils'
import type { GroupActions } from '../../chat/use-group-actions'
import { undoButton } from '../UndoNotice'
import { GroupMark } from './GroupMark'

export type GroupRequest =
  | {
      kind: 'add'
      chats: readonly string[]
      from?: ChatGroup
      onDone?: () => void
    }
  /** The group as it was when the dialog opened. */
  | { kind: 'edit'; group: ChatGroup }

export interface GroupDialogProps {
  open: boolean
  onClose: () => void
  /** The groups in the list, as they are now. */
  groups: readonly ChatGroup[]
  actions: Pick<GroupActions, 'join' | 'create' | 'edit' | 'list'>
}

/** The form's frame; `busy` keeps it open until the engine has answered. */
function GroupForm({
  open,
  onClose,
  busy,
  title,
  description,
  error,
  submit,
  submitLabel,
  canSubmit,
  toUndo,
  children,
}: Pick<GroupDialogProps, 'open' | 'onClose'> & {
  busy: boolean
  title: string
  description?: string
  error: string | null
  submit: (keyboard: boolean) => void
  submitLabel: string
  canSubmit: boolean
  /** Done with the keyboard: it goes on from Undo, once the dialog is gone. */
  toUndo?: RefObject<boolean>
  children: ReactNode
}) {
  const keyboard = useRef(false)
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next && !busy) onClose()
      }}
    >
      <FormDialogContent
        className="flex max-h-[85dvh] w-[min(25rem,calc(100vw-1.5rem))] [--dialog-max-width:25rem] flex-col"
        // Not earlier: the dialog holds the focus as long as it is there.
        finalFocus={() => (toUndo?.current ? undoButton() : true)}
      >
        <form
          noValidate
          className="flex min-h-0 flex-col"
          onSubmit={(event: FormEvent) => {
            event.preventDefault()
            if (canSubmit && !busy) submit(keyboard.current)
          }}
        >
          <div className="flex min-h-0 flex-col gap-4 overflow-y-auto px-6 pt-6 pb-5">
            <div className="flex flex-col gap-1.5 pr-8">
              <FormDialogTitle>{title}</FormDialogTitle>
              {description ? (
                <FormDialogDescription>{description}</FormDialogDescription>
              ) : null}
            </div>
            {children}
            {error ? (
              <p role="alert" className="text-sm break-words text-destructive">
                {error}
              </p>
            ) : null}
          </div>
          <DialogFooter className="m-0 shrink-0">
            <Button
              type="button"
              size="lg"
              variant="secondary"
              disabled={busy}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              size="lg"
              disabled={busy || !canSubmit}
              onClick={(event) => {
                // Enter in a field presses it too, without a pointer.
                keyboard.current = event.detail === 0
              }}
            >
              {submitLabel}
            </Button>
          </DialogFooter>
        </form>
      </FormDialogContent>
    </Dialog>
  )
}

/** "Add to group…": a name makes a group, or finds the one that has it. */
export function AddToGroupDialog({
  open,
  onClose,
  groups,
  actions,
  chats,
  from,
  onDone,
}: GroupDialogProps & {
  chats: readonly string[]
  /** The group they are all in already. */
  from?: ChatGroup
  /** They are in the group now. */
  onDone?: () => void
}) {
  const id = useId()
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /* A group whose chats are all archived has no heading, but its name. */
  const [others, setOthers] = useState<readonly ChatGroup[]>([])
  const { list } = actions
  useEffect(() => {
    let over = false
    list().then(
      (all) => !over && setOthers(all),
      // The ones in the list are there anyway.
      () => undefined,
    )
    return () => {
      over = true
    }
  }, [list])
  const known = new Set(groups.map((group) => group.id))
  const all = [...groups, ...others.filter((group) => !known.has(group.id))]
  const wanted = chatGroupName(name)
  const match = wanted === null ? undefined : groupNamed(all, wanted)
  const offered = all.filter(
    (group) =>
      group.id !== from?.id &&
      group.name.toLowerCase().includes(name.trim().toLowerCase()),
  )
  const toUndo = useRef(false)
  const run = async (done: Promise<{ error?: unknown }>, keyboard: boolean) => {
    setBusy(true)
    setError(null)
    const { error: failed } = await done
    setBusy(false)
    if (failed !== undefined) return setError(sentence(groupErrorText(failed)))
    toUndo.current = keyboard
    onDone?.()
    onClose()
  }
  return (
    <GroupForm
      open={open}
      onClose={onClose}
      busy={busy}
      title={from ? 'Move to group' : 'Add to group'}
      error={error}
      toUndo={toUndo}
      canSubmit={wanted !== null && match?.id !== (from?.id ?? null)}
      submitLabel={
        match ? (from ? 'Move to group' : 'Add to group') : 'Create group'
      }
      submit={(keyboard) => {
        if (match) void run(actions.join(chats, match), keyboard)
        else if (wanted)
          void run(actions.create(chats, { name: wanted }), keyboard)
      }}
    >
      <Input
        aria-label="Group name"
        placeholder="Group name"
        autoComplete="off"
        maxLength={CHAT_GROUP_NAME_MAX}
        value={name}
        onChange={(event) => {
          setName(event.target.value)
          setError(null)
        }}
      />
      {offered.length > 0 ? (
        <ul aria-labelledby={`${id}-groups`} className="flex flex-col">
          <li id={`${id}-groups`} className="sr-only">
            Groups
          </li>
          {offered.map((group) => (
            <li key={group.id}>
              <Pressable
                disabled={busy}
                onClick={(event) =>
                  void run(actions.join(chats, group), event.detail === 0)
                }
                className="flex min-h-9 w-full items-center gap-2 rounded-md px-2 text-left text-sm hover:bg-surface-hover pointer-coarse:min-h-11"
              >
                <GroupMark group={group} />
                <span className="truncate">{group.name}</span>
              </Pressable>
            </li>
          ))}
        </ul>
      ) : null}
    </GroupForm>
  )
}

/** "Edit group": its name, icon and colour, for all its chats at once. */
export function EditGroupDialog({
  open,
  onClose,
  groups,
  actions,
  group,
}: GroupDialogProps & { group: ChatGroup }) {
  const id = useId()
  /* What the change is made over: the newest the person was told of. */
  const [over, setOver] = useState(group)
  const [name, setName] = useState(group.name)
  const [icon, setIcon] = useState(group.icon ?? '')
  const [color, setColor] = useState(group.color)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const wanted = chatGroupName(name)
  const mark = chatGroupIcon(icon)
  const save = async () => {
    if (wanted === null || mark === null) return
    if (
      groupNamed(
        groups.filter((g) => g.id !== group.id),
        wanted,
      )
    ) {
      setError(sentence(NAME_TAKEN))
      return
    }
    const now = groups.find((g) => g.id === group.id)
    // An older one is only the list that lags behind.
    if (now && now.revision > over.revision) {
      setOver(now)
      setError(changedText(now))
      return
    }
    const look: ChatGroupLook = { name: wanted, icon: mark, color }
    setBusy(true)
    setError(null)
    const { error: failed } = await actions.edit(over, look)
    if (failed === undefined) {
      setBusy(false)
      return onClose()
    }
    // The engine knows best what is there now: the list may not show it.
    const all = await actions.list().catch(() => null)
    setBusy(false)
    const read = all?.find((g) => g.id === group.id)
    if (all && !read) setError(goneText(over))
    else if (read && read.revision !== over.revision) {
      setOver(read)
      setError(changedText(read))
    } else setError(sentence(groupErrorText(failed)))
  }
  const field = (change: () => void) => {
    change()
    setError(null)
  }
  return (
    <GroupForm
      open={open}
      onClose={onClose}
      busy={busy}
      title="Edit group"
      description="Every device shows the change, for all its chats at once."
      error={error}
      canSubmit={wanted !== null && mark !== null}
      submitLabel="Save"
      submit={() => void save()}
    >
      <div className="flex flex-wrap gap-3">
        <div className="flex min-w-40 flex-2 flex-col gap-2">
          <Label htmlFor={`${id}-name`}>Name</Label>
          <Input
            id={`${id}-name`}
            autoComplete="off"
            maxLength={CHAT_GROUP_NAME_MAX}
            aria-invalid={wanted === null || undefined}
            value={name}
            onChange={(event) => field(() => setName(event.target.value))}
          />
        </div>
        <div className="flex min-w-24 flex-1 flex-col gap-2">
          <Label htmlFor={`${id}-icon`}>Icon</Label>
          <Input
            id={`${id}-icon`}
            autoComplete="off"
            placeholder="AB or 🚀"
            aria-invalid={mark === null || undefined}
            aria-describedby={`${id}-icon-hint`}
            value={icon}
            onChange={(event) => field(() => setIcon(event.target.value))}
          />
        </div>
      </div>
      <p
        id={`${id}-icon-hint`}
        className={cn(
          'text-xs',
          mark === null ? 'text-destructive' : 'text-ink-faint',
        )}
      >
        An icon is one or two letters, or an emoji. Leave it empty for none.
      </p>
      <div className="flex flex-col gap-2">
        <span id={`${id}-color`} className="text-sm font-medium text-ink">
          Colour
        </span>
        <div
          role="radiogroup"
          aria-labelledby={`${id}-color`}
          className="flex flex-wrap items-center gap-1"
        >
          {[undefined, ...PROJECT_COLORS].map((option) => {
            const selected = option?.value === color
            const label = option?.label ?? 'No colour'
            return (
              <Pressable
                key={label}
                role="radio"
                aria-checked={selected}
                aria-label={selected ? `${label}, selected` : label}
                title={label}
                onClick={() => field(() => setColor(option?.value))}
                className={cn(
                  'flex size-8 items-center justify-center rounded-md transition duration-(--motion-duration-control) pointer-coarse:size-11',
                  selected
                    ? 'bg-surface-selected ring-1 ring-ink-faint/40'
                    : 'hover:bg-surface-hover',
                )}
              >
                <ProjectDot color={option?.value} size="swatch" />
              </Pressable>
            )
          })}
        </div>
      </div>
      <div
        aria-hidden
        className="flex h-9 items-center gap-2 rounded-lg border border-border px-2.5 text-sm font-medium"
      >
        <GroupMark group={{ icon: mark ?? undefined, color }} />
        <span className="min-w-0 truncate">{wanted ?? group.name}</span>
      </div>
    </GroupForm>
  )
}

const sentence = (text: string) =>
  `${text[0]?.toUpperCase() ?? ''}${text.slice(1)}${/[.!?]$/.test(text) ? '' : '.'}`

const goneText = ({ name }: ChatGroup) =>
  `“${name}” is gone: another device ended it, or took its last chat out. Nothing was saved. “Add to group…” in a chat’s menu makes a new one.`

const changedText = (now: ChatGroup) =>
  `This group was changed on another device: it is “${now.name}” now. Save again to use yours.`
