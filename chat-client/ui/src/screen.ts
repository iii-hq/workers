import type { Host } from '@iii-dev/console-ui'
import { createContext, useContext } from 'react'
import type { Conversation, Person, Status } from './api'
import type { ChatModel } from './model'

/** What is beside, or on a narrow screen in place of, the conversation. */
export type Side =
  | { is: 'thread'; id: string }
  | { is: 'threads' }
  | { is: 'drafts'; tab?: 'drafts' | 'scheduled' | 'sent' }
  | { is: 'details' }
  | { is: 'team' }
  | { is: 'machines' }
  | { is: 'person'; name: string }

/** What takes the conversation's place, and not only stands beside it: it is as wide as one. */
export const WIDE: ReadonlySet<Side['is']> = new Set([])

/** What every part of the page can read and do. */
export interface Screen {
  host: Host
  model: ChatModel
  status: Status
  me: Person | undefined
  people: readonly Person[]
  conversations: readonly Conversation[]
  narrow: boolean
  /** This machine was not let in yet: it shows the open channels, and nothing is written from it. */
  outside: boolean
  /** Shows every way to let this machine in. */
  letIn(): void
  openConversation(id: string, message?: string): void
  openThread(id: string): void
  openPerson(name: string): void
  openDirect(name: string): Promise<void>
  show(side: Side | null): void
  /** Runs what a button does; what goes wrong is said on the page. */
  act(what: () => Promise<unknown>): Promise<boolean>
}

export const ScreenContext = createContext<Screen | null>(null)

export function useScreen(): Screen {
  const screen = useContext(ScreenContext)
  if (!screen) throw new Error('outside of the chat page')
  return screen
}
