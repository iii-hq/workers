import type { Host } from '@iii-dev/console-ui'
import { createContext, useContext } from 'react'
import type { Conversation, Person, Status } from './api'
import type { LinkTo } from './links'
import type { ChatModel } from './model'

/** The parts of a conversation's details. */
export type DetailsTab = 'about' | 'people' | 'pins' | 'files'

/** What is beside, or on a narrow screen in place of, the conversation. */
export type Side =
  /** `message`: the answer to bring into view. */
  | { is: 'thread'; id: string; message?: string }
  | { is: 'threads' }
  | { is: 'details'; tab?: DetailsTab }
  | { is: 'browse' }
  | { is: 'team' }
  | { is: 'machines' }
  | { is: 'preferences' }
  | { is: 'person'; name: string }

/** What takes the conversation's place, and not only stands beside it: it is as wide as one. */
export const WIDE: ReadonlySet<Side['is']> = new Set(['browse'])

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
  openThread(id: string, message?: string): void
  /** Where a link to a message or a conversation leads. False when that is not in this person's chat, which is said. */
  openLink(to: LinkTo): Promise<boolean>
  openPerson(name: string): void
  openDirect(name: string): Promise<void>
  show(side: Side | null): void
  /** Asks what a new channel, or a message to somebody, is to be. */
  create(what: 'channel' | 'direct'): void
  /** Runs what a button does; what goes wrong is said on the page. */
  act(what: () => Promise<unknown>): Promise<boolean>
}

export const ScreenContext = createContext<Screen | null>(null)

export function useScreen(): Screen {
  const screen = useContext(ScreenContext)
  if (!screen) throw new Error('outside of the chat page')
  return screen
}
