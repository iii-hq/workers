import { TriangleAlert } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Popover,
  PopoverContent,
  PopoverDescription,
  PopoverTitle,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { IconButton } from '@/components/ui/IconButton'
import { useMachineTrouble } from '@/hooks/use-machine-trouble'
import { getDefaultBackend } from '@/lib/backend'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import {
  type Trouble,
  type TroubleUser,
  troubleExplanation,
  troubleKey,
  troubleTitle,
  troubleUsage,
} from '@/lib/machine-trouble'

/**
 * One icon in the header while the engine's machine runs out of memory, disk
 * or processor, and nothing otherwise. Its popover says what is short, how
 * much is left and what uses the most. It stops nothing: a chat in the list
 * opens, and the person decides there.
 */
export function MachineTroubleNotice({
  enabled = getDefaultBackend().id === 'real',
  size = 'sm',
}: {
  enabled?: boolean
  size?: 'sm' | 'touch'
}) {
  const { troubles, hideUntilOver, hideForAnHour, disableShown } =
    useMachineTrouble(enabled)
  const [open, setOpen] = useState(false)
  const [first] = troubles
  const label = !first
    ? ''
    : troubles.length === 1
      ? troubleTitle(first)
      : `${troubleTitle(first)}, and ${troubles.length - 1} more`
  // Over or hidden: the next one must not open by itself.
  if (!first && open) setOpen(false)

  return (
    <>
      <span role="status" className="sr-only">
        {label}
      </span>
      {first ? (
        <Popover open={open} onOpenChange={setOpen}>
          <PopoverTrigger
            render={<IconButton label={label} variant="quiet" size={size} />}
          >
            <TriangleAlert className="size-4 text-warn" aria-hidden />
          </PopoverTrigger>
          <PopoverContent
            align="end"
            sideOffset={8}
            className="max-h-(--available-height) w-80 max-w-(--available-width) overflow-y-auto"
          >
            {troubles.map((trouble, index) => (
              <TroubleSection
                key={troubleKey(trouble)}
                trouble={trouble}
                names={index === 0}
                onNavigate={() => setOpen(false)}
              />
            ))}
            <div className="flex flex-wrap items-center gap-2 border-t border-border pt-2.5">
              <Button variant="secondary" size="sm" onClick={hideUntilOver}>
                Hide until it’s over
              </Button>
              <Button variant="quiet" size="sm" onClick={hideForAnHour}>
                Hide for 1 hour
              </Button>
              <Button variant="quiet" size="sm" onClick={disableShown}>
                Don’t show again on this device
              </Button>
            </div>
          </PopoverContent>
        </Popover>
      ) : null}
    </>
  )
}

function TroubleSection({
  trouble,
  names,
  onNavigate,
}: {
  trouble: Trouble
  /** Its title names the popover. */
  names: boolean
  onNavigate: () => void
}) {
  return (
    <section className="flex flex-col gap-1">
      {names ? (
        <PopoverTitle>{troubleTitle(trouble)}</PopoverTitle>
      ) : (
        <h2 className="font-medium">{troubleTitle(trouble)}</h2>
      )}
      <PopoverDescription>{troubleExplanation(trouble)}</PopoverDescription>
      {trouble.users.length > 0 ? (
        <>
          <p className="mt-1 text-xs text-muted-foreground">
            Using the most now
          </p>
          <ul className="flex flex-col">
            {trouble.users.map((user) => (
              <li
                key={`${user.kind}:${user.session_id ?? user.name}`}
                className="flex min-h-8 items-center gap-3 text-sm"
              >
                <UserName user={user} onNavigate={onNavigate} />
                <span className="shrink-0 text-muted-foreground tabular-nums">
                  {troubleUsage(trouble.kind, user)}
                </span>
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </section>
  )
}

function UserName({
  user,
  onNavigate,
}: {
  user: TroubleUser
  onNavigate: () => void
}) {
  const conversations = useConversationsCtxOptional()
  const chat = user.session_id
    ? conversations?.conversations.find((item) => item.id === user.session_id)
    : undefined
  if (chat && conversations) {
    return (
      <span className="flex min-w-0 flex-1">
        <Button
          variant="link"
          size="sm"
          className="-ml-2.5 min-w-0 shrink"
          onClick={() => {
            onNavigate()
            conversations.openConversation(chat.id)
          }}
        >
          <span className="truncate">{chat.title || 'Untitled chat'}</span>
        </Button>
      </span>
    )
  }
  const name =
    user.kind === 'chat'
      ? 'A chat that is not in the list'
      : user.kind === 'engine'
        ? 'The iii engine'
        : user.processes > 1 && user.kind === 'process'
          ? `${user.name} (${user.processes} processes)`
          : user.name
  return (
    <span className="min-w-0 flex-1 truncate" title={name}>
      {name}
      {user.kind === 'worker' ? (
        <span className="text-muted-foreground"> · worker</span>
      ) : null}
    </span>
  )
}
