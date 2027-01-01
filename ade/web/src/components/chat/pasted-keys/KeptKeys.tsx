import { KeyRound, X } from '@iii-workers/icons'
import { type RefObject, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import {
  type FieldChoice,
  trustedPress,
  watchPrivateForms,
  WHO_EVENT,
} from '@/lib/pasted-keys/private-form'
import { type KeyChip, removePastedKey } from '@/lib/pasted-keys/store'

export function KeptKeys({
  sessionId,
  items,
  shell,
  enabled,
}: {
  sessionId: string
  items: readonly KeyChip[]
  shell: RefObject<HTMLElement | null>
  enabled: boolean
}) {
  const [choices, setChoices] = useState<readonly FieldChoice[]>([])
  const previous = useRef<readonly KeyChip[]>([])
  useEffect(() => {
    previous.current = []
    setChoices([])
    const pane = shell.current?.closest('[data-chat-session-id]')
    if (!pane || !enabled) return
    return watchPrivateForms(pane, sessionId, setChoices)
  }, [shell, sessionId, enabled])

  useEffect(() => {
    const added = items.some((item) => !previous.current.includes(item))
    previous.current = items
    if (!enabled || !added) return
    const pane = shell.current?.closest('[data-chat-session-id]')
    pane?.dispatchEvent(new CustomEvent(WHO_EVENT))
  }, [shell, items, enabled])

  return (
    <div className="flex flex-col gap-1 border-b border-border px-3 py-2 font-inter text-body">
      {items.map(({ id, name }) => (
        <div
          key={id}
          data-kept-key={id}
          className="flex min-w-0 items-center gap-1.5"
        >
          <KeyRound aria-hidden className="size-4 shrink-0 text-ink-faint" />
          <span className="min-w-0 flex-1 truncate" title={name}>
            {name}
          </span>
          {enabled && choices.length > 0 ? (
            <UseKey
              key={choices[0].direct ? 'direct' : 'choose'}
              id={id}
              choices={choices}
            />
          ) : (
            <span className="text-ink-faint">Kept out of the chat</span>
          )}
          <IconButton
            label={`Remove ${name}`}
            size="sm"
            onClick={() => removePastedKey(sessionId, id)}
          >
            <X aria-hidden className="size-4" />
          </IconButton>
        </div>
      ))}
    </div>
  )
}

function UseKey({
  id,
  choices,
}: {
  id: number
  choices: readonly FieldChoice[]
}) {
  const [open, setOpen] = useState(false)
  const popup = useRef<HTMLDivElement>(null)
  const first = choices[0]
  if (first.direct) {
    return (
      <Button
        type="button"
        size="sm"
        variant="secondary"
        onClick={(event) => {
          if (trustedPress(event.nativeEvent)) first.use(id)
        }}
      >
        Use in the form
      </Button>
    )
  }
  return (
    <Popover
      open={open}
      onOpenChange={(next, details) => {
        if (!next || trustedPress(details.event)) setOpen(next)
      }}
    >
      <PopoverTrigger
        render={
          <Button type="button" size="sm" variant="secondary">
            Use in the form
          </Button>
        }
      />
      <PopoverContent
        ref={popup}
        initialFocus={popup}
        finalFocus={false}
        side="top"
        align="end"
        aria-label="Choose a field"
        className="max-h-(--available-height) max-w-(--available-width) overflow-y-auto"
      >
        {choices.map((field) => (
          <Pressable
            key={JSON.stringify([field.formId, field.id, field.filled])}
            className="flex flex-col rounded-sm px-2 py-1.5 text-left wrap-anywhere hover:bg-surface-hover"
            onClick={(event) => {
              if (trustedPress(event.nativeEvent)) field.use(id)
            }}
          >
            <span className="text-body text-ink-faint">{field.title}</span>
            <span>{field.label}</span>
            {field.filled ? (
              <span className="text-body text-warn">Replace what you typed</span>
            ) : null}
          </Pressable>
        ))}
      </PopoverContent>
    </Popover>
  )
}
