/** What is typed after a `/`. The worker has the list and does what a line says; here is how far a line is. */

import type { Command } from './api'

/** The name and the rest of a line that is a command. A path, `/usr/bin`, is none: it is sent as it is. */
export function readCommand(text: string): { name: string; rest: string; ended: boolean } | null {
  const found = /^\/([a-z-]+)(?:(\s)([\s\S]*))?$/i.exec(text.trimStart())
  return found && { name: found[1].toLowerCase(), rest: (found[3] ?? '').trim(), ended: found[2] !== undefined }
}

/** What others will read of a line: `/me ` and `/msg @ana ` are not said. */
export const saidIn = (text: string) => text.replace(/^\s*\/(?:me|msg\s+\S+)\s+/i, '')

/** It may become a command: others are not told that somebody writes, nor is it said how to send it. */
export const beginsCommand = (text: string) => /^\s*\/[a-z-]*(?:\s|$)/i.test(text)

export type CommandLine =
  /** The name is not whole yet. */
  | { is: 'begun' }
  /** It can go: what is missing in it the worker says. */
  | { is: 'known'; command: Command }
  /** There is none of that name, or it does nothing here. */
  | { is: 'none'; why: string }

/** Null: no command, a text as any. */
export function commandLine(text: string, commands: readonly Command[]): CommandLine | null {
  if (text.trim() === '/') return { is: 'begun' }
  const line = readCommand(text)
  if (!line) return null
  const command = commands.find((c) => c.name === line.name)
  if (command?.here) return { is: 'known', command }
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
