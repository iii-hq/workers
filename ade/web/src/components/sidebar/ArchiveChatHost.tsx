/**
 * Archiving a chat whose project has a script for the end (`on_done`): the
 * page runs it in the chat's worktree, as the person archives the chat here.
 * Nothing else runs it. A chat archived by an agent or another program runs
 * none, and neither does one in a main checkout, which is the person's own.
 */
import {
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { useScriptAllowed } from '@/hooks/use-script-allowed'
import { type ChatProject, NO_PROJECT } from '@/lib/backend/projects'
import { isChatArchived } from '@/lib/chat-list-arrangement'
import { errText } from '@/lib/errors'
import {
  allowScripts,
  doneScriptOf,
  isAllowed,
  ownWorktreePlace,
  type ProjectScript,
  parseProjectScripts,
  projectOfChat,
  readableCommand,
  runsByItself,
  type ScriptPlace,
  type ScriptProject,
} from '@/lib/project-scripts'
import { scriptRunsOf, startScript } from '@/lib/script-runs'
import type { Conversation } from '@/types/chat'
import { ScriptCommand } from '../chat/ScriptCommand'
import { scriptRunText } from '../chat/ScriptRuns'
import { archiveNow, onArchiveChatRequest } from './archive-chat-request'

type Chat = Pick<
  Conversation,
  'id' | 'title' | 'projectId' | 'workingDir' | 'parentId' | 'status' | 'draft'
>

interface Ending {
  chat: Chat
  project: ScriptProject
  script: ProjectScript
  place: ScriptPlace & { worktree: string }
}

/** What the person is asked, or told. */
type Shown =
  | { kind: 'asks'; ending: Ending }
  /** It doesn't run now, for this reason; no script when none could be found. */
  | { kind: 'held'; chat: Chat; script?: ProjectScript; why: string }
  /** It ran and failed, or could not start. */
  | { kind: 'failed'; chat: Chat; title: string; how: string }

/** Each question is a dialog of its own, never the one before with other words. */
type Queued = Shown & { key: number }

/** How long archiving waits for the projects before it says that it can't tell. */
export const PROJECTS_WAIT_MS = 5_000
/** A second click this soon after an answer was meant for the question before. */
const SECOND_CLICK_MS = 500

const LATER =
  "You can run it later from the folder's menu in the chat's side panel."

const isIn = (dir: string | null | undefined, folder: string) =>
  dir === folder || Boolean(dir?.startsWith(`${folder}/`))

/** Who else works in the worktree: a running agent, or another open chat. */
export function worksIn(
  { chat, place }: Pick<Ending, 'chat' | 'place'>,
  /** As they are now, the chat itself among them. */
  chats: readonly Chat[],
  isArchived: (rootId: string) => boolean,
): 'agent' | 'chat' | null {
  const there = chats.filter((other) => isIn(other.workingDir, place.worktree))
  if (there.some(({ status }) => status === 'working')) return 'agent'
  const parents = new Map(chats.map(({ id, parentId }) => [id, parentId]))
  const rootOf = (id: string) => {
    let root = id
    for (let n = 0; n < 50; n += 1) {
      const parent = parents.get(root)
      if (!parent) break
      root = parent
    }
    return root
  }
  const open = there.some(({ id, draft }) => {
    const root = rootOf(id)
    return !draft && root !== chat.id && !isArchived(root)
  })
  return open ? 'chat' : null
}

/** Null while the projects are being read, or when that has never worked;
    'none' on a harness that has no projects now. */
export function projectsToArchiveBy(
  capabilitiesLoaded: boolean,
  state: {
    available: boolean
    loaded: boolean
    error: string | null
    projects: readonly ChatProject[]
  },
): readonly ChatProject[] | 'none' | null {
  if (!capabilitiesLoaded) return null
  if (!state.available) return 'none'
  const read =
    state.loaded && !(state.error !== null && state.projects.length === 0)
  return read ? state.projects : null
}

/** One place a chat pane archives a chat from: it stays when the list goes. */
export function ArchiveChatHost({
  chats,
  projects,
  onOpenChat,
}: {
  chats: readonly Chat[]
  /** See {@link projectsToArchiveBy}. */
  projects: ReturnType<typeof projectsToArchiveBy>
  onOpenChat: (id: string) => void
}) {
  // One after the other: a failure told late waits behind an open question.
  const [queue, setQueue] = useState<readonly Queued[]>([])
  const lastKey = useRef(0)
  const answeredAt = useRef(Number.NEGATIVE_INFINITY)
  const now = useRef({ chats, projects })
  now.current = { chats, projects }
  // A harness that had projects and has none now went away with them.
  const had = useRef(false)
  if (Array.isArray(projects)) had.current = true
  // A chat whose archiving is under way, so that a second click is no other one.
  const busy = useRef(new Set<string>())
  // How the list that asked archives it.
  const ways = useRef(new Map<string, () => void>())
  // Asked for before the projects were known.
  const early = useRef(new Map<string, ReturnType<typeof setTimeout>>())
  const show = (next: Shown) => {
    lastKey.current += 1
    const key = lastKey.current
    setQueue((shown) => [...shown, { ...next, key }])
  }
  const close = () => {
    answeredAt.current = performance.now()
    setQueue((shown) => shown.slice(1))
  }
  /** Every answer but the one that leaves things as they are. */
  const answer = (then: () => void) => () => {
    if (performance.now() - answeredAt.current < SECOND_CLICK_MS) return
    close()
    then()
  }

  const finish = (chatId: string) => {
    busy.current.delete(chatId)
    const archiveIt = ways.current.get(chatId)
    ways.current.delete(chatId)
    if (archiveIt) archiveIt()
    else archiveNow(chatId)
  }

  const run = (ending: Ending) => {
    const { chat, project, script, place } = ending
    // Another tab archived it meanwhile, and ran the script or not.
    if (isChatArchived(chat.id)) {
      busy.current.delete(chat.id)
      return
    }
    // Looked at again: the question may have been open for a while.
    const other = worksIn(ending, now.current.chats, isChatArchived)
    const held = (why: string) => show({ kind: 'held', chat, script, why })
    if (other === 'agent') {
      held("An agent still works in this worktree, so it doesn't run now.")
      return
    }
    if (other === 'chat') {
      held("Another chat works in this worktree, so it doesn't run now.")
      return
    }
    const started = startScript({
      chatId: chat.id,
      project,
      script,
      place: async () => place,
    })
    if (!started) {
      held('It runs in this chat already, or waits there for your answer.')
      return
    }
    finish(chat.id)
    // The chat shows how it went, but nobody looks at an archived one.
    void started.ended.then(() => {
      const end = scriptRunsOf(chat.id).find((r) => r.scriptId === script.id)
      if (end && ['failed', 'lost', 'stopped'].includes(end.state))
        show({
          kind: 'failed',
          chat,
          title:
            end.state === 'lost'
              ? `Nobody knows how ${readableCommand(script.name)} ended`
              : `${readableCommand(script.name)} didn't go through`,
          how: [scriptRunText(end), end.error ?? end.output]
            .filter(Boolean)
            .join('\n'),
        })
    })
  }

  const archive = (id: string) => {
    if (busy.current.has(id) || isChatArchived(id)) return
    const chat = now.current.chats.find((one) => one.id === id)
    const hasProject = chat?.projectId && chat.projectId !== NO_PROJECT
    const projects =
      now.current.projects === 'none'
        ? had.current || hasProject
          ? null
          : []
        : now.current.projects
    if (chat && !projects) {
      if (early.current.has(id)) return
      const tooLong = () => {
        early.current.delete(id)
        if (isChatArchived(id)) return
        busy.current.add(id)
        const why =
          "The projects couldn't be read, so it isn't known whether one has a script to run now."
        show({ kind: 'held', chat, why })
      }
      early.current.set(id, setTimeout(tooLong, PROJECTS_WAIT_MS))
      return
    }
    const project = chat ? projectOfChat(chat, projects ?? []) : null
    const script = doneScriptOf(parseProjectScripts(project?.scripts))
    const dir = chat?.workingDir
    if (!chat || !project || !script || !dir) {
      finish(id)
      return
    }
    busy.current.add(id)
    ownWorktreePlace(dir, project).then(
      (place) => {
        if (!place) {
          finish(id)
          return
        }
        const ending = { chat, project, script, place }
        if (isAllowed(project, script)) run(ending)
        else show({ kind: 'asks', ending })
      },
      (error) =>
        show({
          kind: 'held',
          chat,
          script,
          why: `It couldn't be found out whether the chat has a worktree of its own: ${errText(error)}`,
        }),
    )
  }
  const latest = useRef(archive)
  latest.current = archive
  useEffect(
    () =>
      onArchiveChatRequest((id, way) => {
        if (way) ways.current.set(id, way)
        else ways.current.delete(id)
        latest.current(id)
      }),
    [],
  )
  const state = Array.isArray(projects) ? 'read' : projects
  useEffect(() => {
    const waiting = early.current
    if (state !== null)
      for (const [id, timer] of [...waiting]) {
        clearTimeout(timer)
        waiting.delete(id)
        latest.current(id)
      }
  }, [state])
  useEffect(() => {
    const waiting = early.current
    return () => {
      for (const timer of waiting.values()) clearTimeout(timer)
      waiting.clear()
    }
  }, [])

  const shown = queue[0]
  const asks = shown?.kind === 'asks' ? shown.ending : undefined
  const allowed = useScriptAllowed(asks?.project, asks?.script)
  if (!shown) return null
  if (shown.kind === 'asks') {
    const { ending } = shown
    const { chat, project, script } = ending
    return (
      <Question
        key={shown.key}
        title={`Run ${readableCommand(script.name)} and archive?`}
        text={`The project runs this command in the worktree of “${chat.title}” when you archive that chat.${allowed ? '' : " You haven't allowed it yet."}`}
        command={script.command}
        folders={project.folders}
        note={runsByItself({ ...script, on_done: false })}
        closeLabel="Cancel"
        onClose={() => {
          busy.current.delete(chat.id)
          close()
        }}
      >
        <Button variant="outline" onClick={answer(() => finish(chat.id))}>
          Archive only
        </Button>
        <Button
          onClick={answer(() => {
            allowScripts(project, [script])
            run(ending)
          })}
        >
          Run and archive
        </Button>
      </Question>
    )
  }
  const { chat } = shown
  if (shown.kind === 'held')
    return (
      <Question
        key={shown.key}
        title={
          shown.script
            ? `Archive without running ${readableCommand(shown.script.name)}?`
            : `Archive “${chat.title}”?`
        }
        text={shown.script ? `${shown.why} ${LATER}` : shown.why}
        closeLabel="Cancel"
        onClose={() => {
          busy.current.delete(chat.id)
          close()
        }}
      >
        <Button onClick={answer(() => finish(chat.id))}>Archive</Button>
      </Question>
    )
  return (
    <Question
      key={shown.key}
      told
      title={shown.title}
      text={`The chat “${chat.title}” is archived all the same.`}
      output={shown.how}
      closeLabel="Close"
      onClose={close}
    >
      <Button
        onClick={() => {
          close()
          onOpenChat(chat.id)
        }}
      >
        Open the chat
      </Button>
    </Question>
  )
}

/** As `ConfirmDialog`, with a command or an output and a third answer. */
function Question({
  told = false,
  title,
  text,
  command,
  folders,
  output,
  note,
  closeLabel,
  onClose,
  children,
}: {
  /** It comes by itself, maybe while somebody types: no key they press next is
      an answer. */
  told?: boolean
  title: string
  text: string
  command?: string
  folders?: readonly string[]
  output?: string
  note?: string | null
  closeLabel: string
  onClose: () => void
  children: ReactNode
}) {
  const closeRef = useRef<HTMLButtonElement>(null)
  const textRef = useRef<HTMLElement>(null)
  const first: RefObject<HTMLElement | null> = told ? textRef : closeRef
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        role="alertdialog"
        // Never the answer that runs or archives.
        initialFocus={() => first.current}
        className="flex max-h-[85dvh] flex-col overflow-hidden [--dialog-max-width:27.5rem]"
      >
        <section
          ref={textRef}
          aria-label={title}
          // biome-ignore lint/a11y/noNoninteractiveTabindex: the scrolling region must be reachable by keyboard
          tabIndex={0}
          className="min-h-0 overflow-y-auto overscroll-contain rounded-md break-words focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:ring-inset focus-visible:outline-none"
        >
          {/* Beside the button that closes it. */}
          <div className="pr-8">
            <DialogTitle>{title}</DialogTitle>
          </div>
          <DialogDescription className="mt-2">{text}</DialogDescription>
          {command ? (
            <div className="mt-3">
              <ScriptCommand
                command={command}
                folders={folders}
                className="bg-muted p-3"
              />
            </div>
          ) : null}
          {output ? (
            <pre className="mt-3 mb-0 max-h-48 overflow-auto rounded-md bg-muted p-3 font-mono text-xs break-words whitespace-pre-wrap text-ink">
              {output}
            </pre>
          ) : null}
          {note ? (
            <p className="mt-3 mb-0 text-xs text-ink-faint">{note}</p>
          ) : null}
        </section>
        <DialogFooter className="shrink-0">
          <Button ref={closeRef} variant="ghost" onClick={onClose}>
            {closeLabel}
          </Button>
          {children}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
