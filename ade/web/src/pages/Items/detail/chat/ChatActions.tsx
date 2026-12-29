import { Eye, MessageSquareText } from '@iii-workers/icons'
import { useQuery } from '@tanstack/react-query'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import { listSkills } from '@/lib/backend/directory-prompts'
import { requestComposerFocus } from '@/lib/composer-insert'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { getIiiClient } from '@/lib/iii-client'
import type { ItemKind } from '../../types'
import { findAction } from '../allowed-actions'
import { useItemActions } from '../item-actions'
import { startText, WATCH_DAYS, watchText } from './words'

const LIVE = new Set(['open', 'draft'])

/**
 * By the kind of an item, the functions that watch one, as workers name them:
 * for a worker that doesn't list `watch` among what can be done yet.
 */
const WATCHES: Record<ItemKind, RegExp> = {
  pull_request: /::(?:pr|mr|pull-request|merge-request)::watch$/,
  issue: /::issue::watch$/,
}

/**
 * Whether watching can work here: the item's worker tells a chat about news of
 * this kind, and the skill that takes them is installed.
 */
function useCanWatch(
  worker: string,
  kind: ItemKind,
  isListed: boolean,
  /** There are chats that could watch. */
  hasChats: boolean,
): boolean {
  const { data } = useQuery({
    queryKey: ['items', 'can-watch', worker, kind, isListed],
    queryFn: async () => {
      const client = await getIiiClient()
      if (!isListed) {
        // Only these: all functions of an engine can be megabytes.
        const found = await client.call<{
          functions?: { function_id?: unknown }[]
        }>('engine::functions::list', { search: '::watch' })
        const isTold = found?.functions?.some(
          ({ function_id: id }) =>
            typeof id === 'string' &&
            id.startsWith(`${worker}::`) &&
            WATCHES[kind].test(id),
        )
        if (!isTold) return false
      }
      const skills = await listSkills(client)
      return skills.some(({ id }) => id.split('/').at(-1) === 'babysit')
    },
    enabled: hasChats,
    staleTime: 60_000,
  })
  return data === true
}

function Row({ title, more }: { title: string; more: string }) {
  return (
    <span className="flex max-w-64 min-w-0 flex-col">
      <span>{title}</span>
      <span className="text-xs text-ink-faint">{more}</span>
    </span>
  )
}

/** From an item into a new chat. Nothing is sent before the person sends it. */
export function ChatActions() {
  const { worker, answer } = useItemActions()
  const chats = useConversationsCtxOptional()
  const { item } = answer
  const canWatch = useCanWatch(
    worker,
    item.kind,
    findAction(answer.can, 'watch') !== undefined,
    chats !== null,
  )
  if (!chats) return null
  const open = (text: string) => {
    // Not the item's own title: others wrote that, and it would stand there as
    // if the person had named the chat so.
    const id = chats.createNew({
      text,
      title: `${item.label} in ${item.scope}`,
    })
    // Also where no chat is on the screen: else it would seem to do nothing.
    chats.openConversation(id)
    requestAnimationFrame(() => requestComposerFocus())
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <IconButton label="Start a chat" size="xs">
            <MessageSquareText />
          </IconButton>
        }
      />
      <DropdownMenuContent align="end">
        <DropdownMenuItem onClick={() => open(startText(answer))}>
          <MessageSquareText aria-hidden />
          <Row
            title="Start a chat about this"
            more="A new chat begins with its address. You write the rest, then send it."
          />
        </DropdownMenuItem>
        {canWatch && LIVE.has(item.state.category) ? (
          <DropdownMenuItem onClick={() => open(watchText(answer))}>
            <Eye aria-hidden />
            <Row
              title="Watch this for me"
              more={`A new chat is told what happens, until it is ${item.kind === 'issue' ? 'closed' : 'merged or closed'}, for ${WATCH_DAYS} days at most. It starts when you send it.`}
            />
          </DropdownMenuItem>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
