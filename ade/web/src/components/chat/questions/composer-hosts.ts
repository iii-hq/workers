/**
 * The chat's `ComposerHost`, turned into the one for the composer on screen:
 * the message's, or that of a box which holds the answer to a question.
 */
import type { ReactNode } from 'react'
import { ALL_HARNESS_CAPABILITIES } from '@/lib/harnesses'
import type { ComposerHost, ComposerSendHost } from '../composer/host'

/** The message's own sends: asking for a decided one uses it up, and one that
 *  waits must not go out as the answer. */
export type NoSends = Pick<ComposerSendHost, 'heldSends' | 'claimDraftSend'>

interface MessageBox {
  draft: ComposerHost['draft']
  /** `undefined` leaves the caret to the chat. */
  focus: boolean | undefined
  /** Given while nothing may go out by itself. */
  noSends: NoSends | null
  /** What a send would do isn't known yet: it waits. */
  unread: boolean
  /** A question has just closed: a send is ignored. */
  landed: boolean
}

export function messageHost(host: ComposerHost, box: MessageBox): ComposerHost {
  const { chat, send } = host
  return {
    ...host,
    chat: { ...chat, autoFocus: box.focus ?? chat.autoFocus },
    draft: box.draft,
    send: {
      ...send,
      ...box.noSends,
      submitBlocked: send.submitBlocked || box.unread || box.landed,
      holdSubmit: !box.landed && (send.holdSubmit || box.unread),
    },
  }
}

interface AnswerBox {
  draft: ComposerHost['draft']
  focus: boolean | undefined
  noSends: NoSends
  placeholder: string
  /** Nothing can be written here now. */
  locked: boolean
  takesFiles: boolean
  /** Previous, Next question, Submit. */
  actions: ReactNode
  submit: () => void
}

export function answerHost(host: ComposerHost, box: AnswerBox): ComposerHost {
  const { chat, send } = host
  const capabilities = chat.capabilities ?? ALL_HARNESS_CAPABILITIES
  return {
    ...host,
    chat: {
      ...chat,
      capabilities: {
        ...capabilities,
        attachments: capabilities.attachments && box.takesFiles,
        // A command, not words an answer could hold.
        compact: false,
      },
      blocked: chat.blocked || box.locked,
      idlePlaceholder: box.placeholder,
      blockedPlaceholder: chat.blocked
        ? chat.blockedPlaceholder
        : box.placeholder,
      autoFocus: box.focus ?? chat.autoFocus,
      // They are about the message.
      showSuggestions: false,
      header: undefined,
    },
    draft: box.draft,
    send: {
      ...send,
      ...box.noSends,
      submit: box.submit,
      answerActions: box.actions,
      queueWhileStreaming: true,
      submitBlocked: false,
      holdSubmit: false,
      // What the chat says of a message that stayed is not about an answer.
      dropHeld: undefined,
      onHeldDropped: undefined,
    },
    queue: undefined,
    editQueuedRequest: undefined,
  }
}
