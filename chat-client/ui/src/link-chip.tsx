/** A link to a message of this chat, in a text: where it leads, and it opens here. */

import { errorCode } from '@iii-dev/console-ui/format'
import { Hash, Lock, MessageCircle, MessageSquareText } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import type { Linked } from './api'
import { useWhen } from './bits'
import { type LinkTo, wordsOf } from './links'
import type { ChatModel } from './model'
import { useScreen } from './screen'

/** What was found, by the message. What was not found is asked again: it may come later. */
const found = new WeakMap<ChatModel, Map<string, Linked>>()

export const askLink = async (model: ChatModel, to: LinkTo): Promise<Linked> =>
  model.call<Linked>('message::link', to.message ? { message: to.message } : { conversation: to.conversation })

/** Undefined until it is known, null when it is not in this chat. */
function useLinked(to: LinkTo): Linked | null | undefined {
  const { model } = useScreen()
  const key = to.message ?? to.conversation ?? ''
  const known = found.get(model)?.get(key)
  const [linked, setLinked] = useState<Linked | null | undefined>(known)
  // biome-ignore lint/correctness/useExhaustiveDependencies: the ids decide, not the object that holds them
  useEffect(() => {
    let here = true
    setLinked(known)
    if (known) return
    askLink(model, to).then(
      (answer) => {
        const all = found.get(model) ?? new Map<string, Linked>()
        found.set(model, all.set(key, answer))
        if (here) setLinked(answer)
      },
      (error) => {
        if (here && errorCode(error) === 'NOT_FOUND') setLinked(null)
      },
    )
    return () => {
      here = false
    }
  }, [model, key])
  return linked
}

export function LinkChip({ to }: { to: LinkTo }) {
  const { conversations, openLink } = useScreen()
  const when = useWhen()
  const answer = useLinked(to)
  const c = conversations.find((c) => c.id === answer?.conversation)
  // What they can read is in the list. A channel they were taken out of since is named to them nowhere.
  const linked = answer && !c ? null : answer
  if (linked === null) {
    return (
      <span className="tc-link-chip" data-gone="" title="It is not in your chat.">
        <MessageSquareText size={16} />
        <span>{`A ${to.message ? 'message' : 'conversation'} you cannot read`}</span>
      </span>
    )
  }
  // A channel can be called otherwise since.
  const title = c ? (c.kind === 'direct' ? c.title : `#${c.title}`) : linked?.title
  const words = linked
    ? wordsOf(title, linked.person?.display_name, linked.at ? when.short(linked.at) : null)
    : 'A message'
  const Glyph = !linked?.kind
    ? MessageSquareText
    : linked.kind === 'direct'
      ? MessageCircle
      : linked.kind === 'private'
        ? Lock
        : Hash
  return (
    <button
      className="tc-link-chip"
      onClick={() => openLink(to)}
      title={linked?.at ? when.full(linked.at) : undefined}
      type="button"
    >
      <Glyph size={16} />
      <span>{linked?.kind === 'open' || linked?.kind === 'private' ? words.replace(/^#/, '') : words}</span>
    </button>
  )
}
