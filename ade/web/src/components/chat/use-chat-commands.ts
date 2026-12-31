import { useMemo, useRef } from 'react'
import { shiftOffsets } from '@/lib/attachments/placement'
import { describeSideChatError, openSideChat } from '@/lib/backend/side-chats'
import { sendDraftWhenReady } from '@/lib/composer-insert'
import { errText } from '@/lib/errors'
import { type GoalWord, goalWord } from '@/lib/goal'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  CLEAR_COMMAND,
  type OwnCommand,
  parseCompactCommand,
  parseOwnCommand,
  type SlashCommand,
} from '@/lib/slash-commands'
import { agentHasCommand, findListedWorkerCommand } from '@/lib/slash-lists'
import {
  type FoundWorkerCommand,
  leadingCommand,
  runWorkerCommand,
} from '@/lib/worker-commands'
import type { Attachment } from '@/types/chat'

/** A worker that takes longer than this gets a line in the chat. */
const SLOW_MS = 3_000

const GOAL = '/goal'

interface Typed {
  text: string
  attachments: Attachment[]
}

/** The message that sets a goal is sent like any other. */
function setsGoal({ entry, rest }: OwnCommand, typed: Typed): boolean {
  return (
    entry.command === GOAL &&
    !entry.disabled &&
    typed.attachments.length === 0 &&
    rest.trim() !== '' &&
    goalWord(rest) === null
  )
}

interface ChatCommandsHost {
  conversationId: string
  /** The harness that runs the chat; iii when absent. */
  harness: string | undefined
  /** The commands are the console's own: none in a story or a read-only chat. */
  enabled: boolean
  /** The page doesn't know yet what this harness can. */
  loading: boolean
  /** This chat is a side chat itself. */
  inSideChat: boolean
  /** The engine keeps side chats; without them `/side` says so. */
  sideChats: boolean
  /** The agent that runs this chat allows them (`capabilities.side_chats`). */
  agentHasSideChats: boolean
  hasReply: boolean
  /** Why the model can't be changed now. */
  modelFixed: string | null
  /** For good: the chat's agent chooses it, and no page can. */
  modelIsTheAgents: boolean
  openModelPicker: () => void
  /** Why no fresh session can start now. */
  clearFixed: string | null
  /** The next message starts a fresh session. */
  armFreshSession: () => void
  /** Why this chat can't have a goal. Undefined: its agent has its own `/goal`,
   *  or none, and it isn't this page's to run. */
  goalFixed: string | null | undefined
  /** Why no goal can be set, while the one there is can still be stopped. */
  newGoalFixed: string | null
  /** The chat's goal in one sentence. */
  describeGoal: () => string
  changeGoal: (word: GoalWord) => Promise<void>
  /** False when this chat is not on screen any more. */
  showSideChat: (id: string) => boolean
  /** Puts a message into the draft of a chat, and answers its text there. */
  addToDraft: (conversationId: string, typed: Typed) => string | undefined
  /** Back into this chat's composer, once that has cleared itself. */
  giveBack: (typed: Typed) => Promise<void>
  /** How often Stop was pressed here. When it was during a lookup, the words are
   *  the host's to give back. */
  stopCount: () => number
  warn: (text: string) => void
  /** A line in the chat that is no warning. */
  say: (text: string) => void
}

/**
 * The `/` commands this page carries out itself: `/model` opens the picker,
 * `/side` (or `/btw`) asks in a new side chat while this one goes on
 * (an agent's own command of that name comes first), and
 * `/clear` has the next message start a fresh session. `/goal` shows, pauses,
 * resumes and clears the chat's goal; with other words it is the message that
 * sets one, and the harness reads it. A command that a worker
 * brings runs there, for the person, and only fills the composer.
 */
export function useChatCommands(host: ChatCommandsHost): {
  commands: SlashCommand[]
  /** Carries `typed` out when it is one of them. Null or false: a message. */
  run: (typed: Typed) => Promise<boolean> | null
} {
  const { enabled, loading, inSideChat, sideChats, hasReply, modelFixed } = host
  const otherAgent = Boolean(
    host.harness && host.harness !== DEFAULT_HARNESS_ID,
  )
  const { openModelPicker, clearFixed, armFreshSession, goalFixed } = host
  const { modelIsTheAgents, agentHasSideChats } = host
  const commands = useMemo((): SlashCommand[] => {
    if (!enabled) return []
    const notYet = loading
      ? 'This page is still loading. Try again in a moment.'
      : undefined
    const sideFixed = inSideChat
      ? 'This is already a side chat. Ask in it directly.'
      : !sideChats
        ? 'Needs a newer harness worker.'
        : otherAgent && !agentHasSideChats
          ? "This chat's agent can't have side chats."
          : hasReply
            ? undefined
            : 'A side chat starts from a reply, and this chat has none yet.'
    return [
      {
        command: '/model',
        description: 'Choose the model of this chat',
        anywhere: true,
        disabled: modelFixed ?? undefined,
        yields: modelIsTheAgents,
        run: openModelPicker,
      },
      {
        command: '/side',
        description:
          'Ask a question in a new side chat; add it after the command',
        disabled: notYet ?? sideFixed,
        yields: otherAgent,
        text: true,
      },
      {
        command: '/btw',
        description: 'Same as /side',
        disabled: notYet ?? sideFixed,
        yields: otherAgent,
        text: true,
      },
      {
        command: CLEAR_COMMAND,
        description: 'Start a fresh session; earlier messages stay visible',
        disabled: notYet ?? clearFixed ?? undefined,
        alone: true,
        run: armFreshSession,
      },
      ...(goalFixed === undefined
        ? []
        : [
            {
              command: GOAL,
              description:
                'Go on until a goal is met; add what to reach, or pause, resume or clear',
              disabled: notYet ?? goalFixed ?? undefined,
              text: true,
            },
          ]),
    ]
  }, [
    enabled,
    loading,
    inSideChat,
    otherAgent,
    agentHasSideChats,
    sideChats,
    hasReply,
    modelFixed,
    modelIsTheAgents,
    openModelPicker,
    clearFixed,
    armFreshSession,
    goalFixed,
  ])

  const refuseWords = async (typed: Typed, why: string) => {
    await host.giveBack(typed)
    host.warn(why)
    return true
  }
  /** False when Stop came before anything was sent. */
  const carryOut = async (own: OwnCommand, typed: Typed): Promise<boolean> => {
    const lead = typed.text.length - own.rest.length
    const rest = {
      text: own.rest,
      attachments: shiftOffsets(typed.attachments, -lead),
    }
    const refuse = (why: string) => refuseWords(typed, why)
    if (own.entry.disabled) return refuse(own.entry.disabled)
    if (own.entry.run) {
      // The words and files beside it are no part of the command.
      if (rest.text || rest.attachments.length > 0) await host.giveBack(rest)
      own.entry.run()
      return true
    }
    if (parseCompactCommand(rest.text)) {
      return refuse(
        "/compact is a command in the side chat too, so it can't be asked about like that. Write a word before it.",
      )
    }
    if (own.entry.command === GOAL) {
      if (typed.attachments.length > 0) {
        return refuse(
          '/goal takes no files. Remove them, or name them in the goal.',
        )
      }
      const word = goalWord(own.rest)
      if (word) await host.changeGoal(word)
      else host.say(host.describeGoal())
      return true
    }
    // The side chat stores its files itself, from their bytes.
    const gone = rest.attachments.find((file) => !file.file)
    if (gone) {
      return refuse(
        `${gone.name} is not on this page any more, so it can't go into a side chat. Attach it again.`,
      )
    }
    const stops = host.stopCount()
    try {
      const side = await openSideChat({ sessionId: host.conversationId })
      if (host.stopCount() !== stops) return false
      const text = host.addToDraft(side.session_id, {
        text: rest.text,
        attachments: rest.attachments.map(
          ({ attachmentId: _here, ...file }) => file,
        ),
      })
      if (rest.text && text)
        sendDraftWhenReady(side.session_id, text, { message: true })
      if (!host.showSideChat(side.session_id) && text) {
        host.warn(
          'Your question waits in its side chat, because you left this chat before it opened. It goes out when you open that side chat.',
        )
      }
      return true
    } catch (error) {
      return refuse(`Side chat not started. ${describeSideChatError(error)}`)
    }
  }
  const askWorker = async (found: FoundWorkerCommand, typed: Typed) => {
    const refuse = (why: string) => refuseWords(typed, why)
    if ('choices' in found) {
      return refuse(
        found.choices.length > 1
          ? `Several workers have this command: ${found.choices.join(', ')}. Write the one you mean.`
          : `This command is another worker's by now: ${found.choices[0]}. Write it like that if you mean it.`,
      )
    }
    const { command, rest } = found
    const written = `/${command.worker}:${command.name}`
    if (typed.attachments.length > 0) {
      return refuse(`${written} takes no files.`)
    }
    const slow = setTimeout(
      () => host.say(`${written} is still working…`),
      SLOW_MS,
    )
    try {
      const answer = await runWorkerCommand(command, rest, host.conversationId)
      if (answer.insert) {
        await host.giveBack({ text: answer.insert, attachments: [] })
      }
      if (answer.notice || !answer.insert) {
        host.say(
          `${command.worker}: ${answer.notice ?? 'done, with no answer.'}`,
        )
      }
    } catch (error) {
      await refuse(`${written} failed: ${errText(error)}`)
    } finally {
      clearTimeout(slow)
    }
  }
  const askedAbout = useRef<string | null>(null)
  /** Nobody can say whose command it is. False once it is sent again as it is:
   *  then it is meant as text. */
  const holdBack = async (typed: Typed) => {
    const again = askedAbout.current === typed.text.trim()
    askedAbout.current = again ? null : typed.text.trim()
    if (again) return false
    await host.giveBack(typed)
    host.warn(
      `Could not look up whether ${leadingCommand(typed.text)?.word} is a command, so nothing was sent. Send it again: if it still can't be looked up, it goes out as text.`,
    )
    return true
  }
  const ofWorker = async (typed: Typed) => {
    const stops = host.stopCount()
    const found = await findListedWorkerCommand(
      typed.text,
      host.harness,
      commands,
    )
    if (host.stopCount() !== stops) return false
    if (found === 'unread') return holdBack(typed)
    askedAbout.current = null
    if (found) await askWorker(found, typed)
    return found !== null
  }
  const unlessTheAgentHas = async (own: OwnCommand, typed: Typed) => {
    const stops = host.stopCount()
    const agents = await agentHasCommand(host.harness, own.entry.command)
    if (host.stopCount() !== stops) return false
    if (agents === 'unread') return holdBack(typed)
    askedAbout.current = null
    if (agents) return false
    return carryOut(own, typed)
  }
  const run = (typed: Typed) => {
    // Only the same words again are the answer to that question.
    if (askedAbout.current !== typed.text.trim()) askedAbout.current = null
    const own = parseOwnCommand(typed.text, commands)
    if (own?.entry.yields) return unlessTheAgentHas(own, typed)
    if (own && setsGoal(own, typed)) {
      const why = host.newGoalFixed
      return why === null ? null : refuseWords(typed, why)
    }
    if (own) return carryOut(own, typed)
    // Null at once for all that can't be one: a message must not wait.
    return enabled && leadingCommand(typed.text) ? ofWorker(typed) : null
  }
  return { commands, run }
}
