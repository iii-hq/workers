import { useEffect, useState } from 'react'
import type { Command } from './api'
import type { ChatModel } from './model'

const known = new WeakMap<ChatModel, Map<string, Command[]>>()

/** The commands of a conversation, asked for once somebody begins one. */
export function useCommands(model: ChatModel, conversation: string, wanted: boolean): readonly Command[] | null {
  const all = known.get(model) ?? new Map<string, Command[]>()
  known.set(model, all)
  const [, show] = useState(0)
  const have = all.get(conversation)
  useEffect(() => {
    if (!wanted || have) return
    let here = true
    model.call<{ commands: Command[] }>('command::list', { conversation }).then(
      ({ commands }) => {
        all.set(conversation, commands)
        if (here) show((n) => n + 1)
      },
      // The worker says what is wrong with a line when it is sent.
      () => {},
    )
    return () => {
      here = false
    }
  }, [model, conversation, wanted, have, all])
  return have ?? null
}
