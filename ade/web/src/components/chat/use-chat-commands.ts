import { useMemo } from 'react'
import { shiftOffsets } from '@/lib/attachments/placement'
import { describeSideChatError, openSideChat } from '@/lib/backend/side-chats'
import { sendDraftWhenReady } from '@/lib/composer-insert'
import {
  type OwnCommand,
  parseOwnCommand,
  type SlashCommand,
} from '@/lib/slash-commands'
import type { Attachment } from '@/types/chat'

interface Typed {
  text: string
  attachments: Attachment[]
}

interface ChatCommandsHost {
  conversationId: string
  /** The commands are the console's own: none in a story or a read-only chat. */
  enabled: boolean
  /** This chat is a side chat itself. */
  inSideChat: boolean
  /** The engine keeps side chats; without them there is no `/side`. */
  sideChats: boolean
  hasReply: boolean
  /** Why the model can't be changed now. */
  modelFixed: string | null
  openModelPicker: () => void
  showSideChat: (id: string) => void
  /** Puts a message into the draft of a chat, and answers its text there. */
  addToDraft: (conversationId: string, typed: Typed) => string | undefined
  /** Back into this chat's composer, once that has cleared itself. */
  giveBack: (typed: Typed) => Promise<void>
  warn: (text: string) => void
}

/**
 * The `/` commands this page carries out itself: `/model` opens the picker,
 * `/side` (or `/btw`) asks in a new side chat while this one goes on.
 */
export function useChatCommands(host: ChatCommandsHost): {
  commands: SlashCommand[]
  /** Carries `typed` out when it is one of them; null when it is a message. */
  run: (typed: Typed) => Promise<void> | null
} {
  const { enabled, inSideChat, sideChats, hasReply, modelFixed } = host
  const { openModelPicker } = host
  const commands = useMemo((): SlashCommand[] => {
    if (!enabled) return []
    const sideFixed = inSideChat
      ? 'This is already a side chat. Ask in it directly.'
      : hasReply
        ? undefined
        : 'A side chat starts from a reply, and this chat has none yet.'
    return [
      {
        command: '/model',
        description: 'Choose the model of this chat',
        anywhere: true,
        disabled: modelFixed ?? undefined,
        run: openModelPicker,
      },
      ...(sideChats || inSideChat
        ? [
            {
              command: '/side',
              description:
                'Ask a question in a new side chat; add it after the command',
              disabled: sideFixed,
              text: true,
            },
            {
              command: '/btw',
              description: 'Same as /side',
              disabled: sideFixed,
              text: true,
            },
          ]
        : []),
    ]
  }, [enabled, inSideChat, sideChats, hasReply, modelFixed, openModelPicker])

  const carryOut = async (own: OwnCommand, typed: Typed) => {
    const lead = typed.text.length - own.rest.length
    const rest = {
      text: own.rest,
      attachments: shiftOffsets(typed.attachments, -lead),
    }
    const refuse = async (why: string) => {
      await host.giveBack(typed)
      host.warn(why)
    }
    if (own.entry.disabled) return refuse(own.entry.disabled)
    if (own.entry.run) {
      // The words and files beside it are no part of the command.
      if (rest.text || rest.attachments.length > 0) await host.giveBack(rest)
      own.entry.run()
      return
    }
    // The side chat stores its files itself, from their bytes.
    const gone = rest.attachments.find((file) => !file.file)
    if (gone) {
      return refuse(
        `${gone.name} is not on this page any more, so it can't go into a side chat. Attach it again.`,
      )
    }
    try {
      const side = await openSideChat({ sessionId: host.conversationId })
      const text = host.addToDraft(side.session_id, {
        text: rest.text,
        attachments: rest.attachments.map(
          ({ attachmentId: _here, ...file }) => file,
        ),
      })
      if (rest.text && text) sendDraftWhenReady(side.session_id, text)
      host.showSideChat(side.session_id)
    } catch (error) {
      return refuse(`Side chat not started. ${describeSideChatError(error)}`)
    }
  }
  const run = (typed: Typed) => {
    const own = parseOwnCommand(typed.text, commands)
    return own ? carryOut(own, typed) : null
  }
  return { commands, run }
}
