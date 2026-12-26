import { createContext } from 'react'
import type { Conversation } from '@/types/chat'

/**
 * The listed chats, for a row's details dialog: a sub-agent's account is read
 * from its parent. Beside the props, as the list is new with every change of
 * any chat.
 */
export const ListedConversations = createContext<
  readonly Conversation[] | undefined
>(undefined)
