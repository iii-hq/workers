/** What is typed after a `/`. The worker has the list and does what a line says; here is how far a line is. */

import { useEffect, useState } from 'react'
import type { Command } from './api'
import type { ChatModel } from './model'

/** The name and the rest of a line that is a command. A path, `/usr/bin`, is none: it is sent as it is. */
export function readCommand(text: string): { name: string; rest: string; ended: boolean } | null {
  const found = /^\/([a-z-]+)(?:(\s)([\s\S]*))?$/i.exec(text.trimStart())
  return found && { name: found[1].toLowerCase(), rest: (found[3] ?? '').trim(), ended: found[2] !== undefined }
}

export type CommandLine =
  /** The name is not whole yet. */
  | { is: 'begun' }
  | { is: 'known'; command: Command; complete: boolean }
  /** There is none of that name, or it does nothing here. */
  | { is: 'none'; why: string }

/** Null: no command, a text as any. */
export function commandLine(text: string, commands: readonly Command[]): CommandLine | null {
  if (text.trim() === '/') return { is: 'begun' }
  const line = readCommand(text)
  if (!line) return null
  const command = commands.find((c) => c.name === line.name)
  if (command?.here) {
    const words = line.rest ? line.rest.split(/\s+/).length : 0
    return { is: 'known', command, complete: words >= command.least }
  }
  if (command) return { is: 'none', why: `/${line.name} does nothing here.` }
  const begun = !line.ended && commands.some((c) => c.here && c.name.startsWith(line.name))
  return begun ? { is: 'begun' } : { is: 'none', why: `No command is called /${line.name}.` }
}

/** Those that fit what is typed so far. None once one is whole. */
export function commandsFor(text: string, commands: readonly Command[]): Command[] {
  const typed = /^\/([a-z-]*)$/i.exec(text)?.[1].toLowerCase()
  if (typed === undefined) return []
  const found = commands.filter((c) => c.here && c.name.startsWith(typed))
  return found.some((c) => c.name === typed && c.least === 0) ? [] : found
}

/** What choosing one writes: of "/msg @ana" the person is still to be chosen, of "/pause 1h" the time to be said. */
export function begin(command: Command): string {
  const [name, next = ''] = command.shown.split(' ')
  if (command.least === 0) return name
  if (next.startsWith('@')) return `${name} @`
  return /^[a-z]+$/.test(next) ? `${name} ${next} ` : `${name} `
}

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
