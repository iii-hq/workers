import { CornerDownLeft, Maximize2 } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { NewChatStart } from '@/components/projects/AskProject'
import { Button } from '@/components/shadcn/button'
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { attachmentsFromFiles } from '@/lib/attachments/from-files'
import { withOwnNames } from '@/lib/attachments/names'
import { getDefaultBackend } from '@/lib/backend'
import { recentFolderPaths } from '@/lib/backend/folders'
import { projectOf } from '@/lib/backend/projects'
import { effectiveModel } from '@/lib/conversation-provider'
import { formatBinding } from '@/lib/keybindings/bindings'
import { isSendEvent, sendBinding, useSendKey } from '@/lib/send-key'
import { loadLastModel, loadLastThinkingLevel } from '@/lib/storage'
import { useExtComposerActions } from '@/lib/ui-slots'
import { VOICE_ACTION_ID } from '@/lib/voice-setup'
import {
  type AgentProfileChangeOptions,
  type AgentProfileSnapshot,
  type Attachment,
  DEFAULT_THINKING_LEVEL,
  type ModelId,
  type ModelOption,
  type ThinkingLevel,
} from '@/types/chat'
import { AgentProfilePicker } from './AgentProfilePicker'
import { AttachmentButton } from './AttachmentButton'
import { AttachmentChip } from './AttachmentChip'
import { DirectoryPicker } from './DirectoryPicker'
import { ModelPicker } from './ModelPicker'
import {
  DEFAULT_SYSTEM_PROMPT_STATE,
  type SystemPromptState,
} from './system-prompt-selection'
import { useProjectCloneBanner } from './useProjectCloneBanner'
import { VoiceSetupMic } from './VoiceSetupMic'

export interface NewChatDraft {
  text: string
  model: ModelId | null
  thinkingLevel: ThinkingLevel
  workingDir: string | null
  /** The chat's name, when it is not to come from its first message. */
  title?: string
  /** "No project" was picked: the chat starts without a folder, and the
      last-used one is not filled in behind it. */
  noProject?: boolean
  /** It goes on in `workingDir` as it is, and gets no worktree of its own. */
  keepFolder?: boolean
  /** The project it belongs to, when its folder does not say: a worktree
      lies outside the project's own. */
  projectId?: string
  /** The Directory agent profile to freeze onto the chat, if one is chosen. */
  agentProfile?: AgentProfileSnapshot
  systemPrompt: SystemPromptState
  /** Files attached in the dialog; they go out with the first message. */
  attachments: Attachment[]
}

interface NewChatDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  modelOptions: ModelOption[]
  catalogLoading: boolean
  /** The user pressed Create: start the chat and send this first message. */
  onCreate: (draft: NewChatDraft) => void
  /** Carry the dialog's choices into a blank chat, unsent, to finish there. */
  onOpenFull?: (draft: NewChatDraft) => void
  /** The project picked before the dialog opened, with what was pasted then. */
  start?: NewChatStart | null
}

/** The id an injected composer action (the voice worker's mic) is handed
 *  before the chat exists; dictation types into the focused field. */
const DIALOG_ACTION_SESSION = 'new-chat-dialog'

/** The model the dialog opens on: the last one used when it is still
 *  offered, else the first in the catalogue. */
function startingModel(options: ModelOption[]): ModelId | null {
  const last = loadLastModel()
  if (last && options.some((option) => option.id === last)) return last
  return options[0]?.id ?? null
}

/**
 * New chat as one decision, Conductor-style: pick the project, say what to
 * work on, pick the model, press Create. The chat is created with the first
 * message already on its way, so the composer never shows an empty draft.
 *
 * Every row is a control the chat already has (the directory picker, the
 * agent profile picker and the model picker from the composer), so a choice
 * made here is the same choice the chat would have offered one step later.
 */
export function NewChatDialog({
  open,
  onOpenChange,
  modelOptions,
  catalogLoading,
  onCreate,
  onOpenFull,
  start,
}: NewChatDialogProps) {
  const [text, setText] = useState('')
  const sendKey = useSendKey()
  // The send key's modifier caps (⌘, ⌥ or ⇧), shown ahead of the Enter cap.
  const sendModifiers = formatBinding(sendBinding(sendKey)).slice(0, -1)
  const [attachments, setAttachments] = useState<Attachment[]>([])
  // Only what the person or a profile picked. Without a pick, or while the
  // picked one is not offered, it is the starting model of the list as it is.
  // A profile may name its model without the provider.
  const [named, setModel] = useState<ModelId | null>(null)
  const pickedModel = named && effectiveModel({ model: named }, modelOptions)
  // biome-ignore lint/correctness/useExhaustiveDependencies: each opening reads the last model again.
  const model = useMemo(
    () =>
      pickedModel &&
      (modelOptions.length === 0 ||
        modelOptions.some((option) => option.id === pickedModel))
        ? pickedModel
        : startingModel(modelOptions),
    [open, pickedModel, modelOptions],
  )
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel>(
    DEFAULT_THINKING_LEVEL,
  )
  const [workingDir, setWorkingDir] = useState<string | null>(null)
  const [noProject, setNoProject] = useState(false)
  const [agentProfile, setAgentProfile] = useState<AgentProfileSnapshot>()
  const [systemPrompt, setSystemPrompt] = useState<SystemPromptState>(
    DEFAULT_SYSTEM_PROMPT_STATE,
  )
  const textareaRef = useRef<HTMLTextAreaElement>(null)
  // Files still being read, and the button pressed meanwhile: the draft
  // leaves once they are in it.
  const [reading, setReading] = useState(0)
  const [leaving, setLeaving] = useState<'create' | 'full' | null>(null)
  // The same, known at once: a press just as the last file arrives must not
  // send beside the one that waited.
  const waiting = useRef<'create' | 'full' | null>(null)
  const wait = (how: 'create' | 'full' | null) => {
    waiting.current = how
    setLeaving(how)
  }
  const opening = useRef(0)
  // It closes a moment after its draft has left: that goes once.
  const left = useRef(false)
  /** The files that could not be attached, by name. */
  const [unread, setUnread] = useState<string[]>([])
  const read = async (files: readonly File[]) => {
    const own = opening.current
    setReading((count) => count + 1)
    const results = await Promise.allSettled(
      files.map(async (file) => {
        // A chip needs no byte of most files: whether there are any shows here.
        await file.slice(0, 1).arrayBuffer()
        return attachmentsFromFiles([file])
      }),
    )
    // The dialog was closed: these belong to nothing any more.
    if (own !== opening.current) return
    const nameOf = (file: File) => file.name || 'the pasted file'
    const failed = files.filter((_, i) => results[i].status === 'rejected')
    // To go on without them is for the person to say, with another press.
    if (failed.length > 0) wait(null)
    // A name stays until that file is attached after all.
    const tried = new Set(files.map(nameOf))
    setUnread((current) => [
      ...current.filter((name) => !tried.has(name)),
      ...new Set(failed.map(nameOf)),
    ])
    const found = results.flatMap((result) =>
      result.status === 'fulfilled' ? result.value : [],
    )
    setAttachments((current) => [...current, ...withOwnNames(found, current)])
    setReading((count) => count - 1)
  }

  // Each opening starts from the user's last choices, not from the
  // previous dialog's leftovers. Only an opening: a model list that is read
  // again meanwhile must not empty what is being written.
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above.
  useEffect(() => {
    if (!open) {
      // Cleared on close, not on open: the picker's own default pick lands
      // while the dialog opens and must not be wiped behind it.
      setAgentProfile(undefined)
      setSystemPrompt(DEFAULT_SYSTEM_PROMPT_STATE)
      setModel(null)
      return
    }
    setText(start?.text ?? '')
    setAttachments([])
    setReading(0)
    setUnread([])
    wait(null)
    left.current = false
    if (start?.files.length) void read(start.files)
    setThinkingLevel(loadLastThinkingLevel() ?? DEFAULT_THINKING_LEVEL)
    setNoProject(start?.noProject ?? false)
    setWorkingDir(
      start?.workingDir === undefined
        ? (recentFolderPaths()[0] ?? null)
        : start.workingDir,
    )
    return () => {
      opening.current++
    }
  }, [open])

  // A profile brings its model and reasoning effort, as it does in the
  // composer; the pickers below still have the last word.
  const changeAgentProfile = (
    next: AgentProfileSnapshot | undefined,
    options?: AgentProfileChangeOptions,
  ) => {
    setAgentProfile(next)
    if (!next) return
    if (next.model) setModel(next.model)
    if (!options?.keepThinkingLevel || next.reasoningEffort) {
      setThinkingLevel(next.reasoningEffort ?? DEFAULT_THINKING_LEVEL)
    }
  }

  // The voice worker's mic (and any other injected composer action), the
  // same component the composer's toolbar mounts. Dictation types into the
  // field that had focus, so it lands in the prompt below.
  const extActions = useExtComposerActions()
  const actions = useMemo(() => {
    const nodes = [...extActions]
      .sort((a, b) => a.id.localeCompare(b.id))
      .map(({ id, render: Action }) => (
        <Action
          key={id}
          sessionId={DIALOG_ACTION_SESSION}
          isStreaming={false}
        />
      ))
    // No voice worker yet: the ADE's stand-in mic sets it up.
    if (!extActions.some((action) => action.id === VOICE_ACTION_ID)) {
      nodes.unshift(<VoiceSetupMic key="voice-setup" />)
    }
    return nodes
  }, [extActions])

  const draft = (): NewChatDraft => ({
    text: text.trim(),
    model,
    thinkingLevel,
    workingDir,
    ...(noProject && !workingDir ? { noProject: true } : {}),
    agentProfile,
    systemPrompt,
    attachments,
  })

  // As in a chat: a project that is still being cloned takes no message yet.
  const { projects } = useChatProjects(getDefaultBackend().id === 'real')
  const { projectCloneBanner, projectCloneSendBlockReason } =
    useProjectCloneBanner(open ? projectOf(workingDir, projects) : null)
  const ready = text.trim().length > 0 && projectCloneSendBlockReason === null
  const leave = (how: 'create' | 'full') => {
    if (!open || left.current || (how === 'create' && !ready)) return
    if (reading > 0) {
      wait(how)
      return
    }
    wait(null)
    left.current = true
    if (how === 'create') onCreate(draft())
    else onOpenFull?.(draft())
    onOpenChange(false)
  }
  useEffect(() => {
    const how = waiting.current
    if (how === null || reading > 0) return
    wait(null)
    leave(how)
  })

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        aria-describedby={undefined}
        className="flex w-[min(56rem,calc(100vw-2rem))] max-w-none [--dialog-max-width:none] flex-col gap-0 overflow-visible bg-dialog-surface p-0 font-inter text-foreground ring-1 ring-dialog-edge"
        initialFocus={textareaRef}
      >
        <DialogTitle className="sr-only">New chat</DialogTitle>

        {/* Where: the project the chat works in, as a dropdown chip in the
 corner. The caret and the tooltip say it can be changed; the
 path lives in the tooltip so the chip stays one word wide. */}
        <div className="flex h-12 items-center gap-2 border-b border-border pr-12 pl-2">
          <DirectoryPicker
            value={workingDir}
            onChange={(dir) => {
              setNoProject(false)
              setWorkingDir(dir)
            }}
            noProject={{
              selected: noProject,
              onSelect: () => {
                setNoProject(true)
                setWorkingDir(null)
              },
            }}
            triggerAppearance="chip"
            emptyLabel="Choose folder"
            popoverAlign="start"
            className="max-w-[min(20rem,60vw)]"
          />
          {/* The way out to the full composer, beside the close button:
 what is typed and chosen here comes along, unsent. */}
          {onOpenFull ? (
            <IconButton
              label="Open as a full chat"
              tooltipSide="bottom"
              onClick={() => leave('full')}
              className="ml-auto"
            >
              <Maximize2 className="size-4" aria-hidden />
            </IconButton>
          ) : null}
        </div>

        {/* What: the first message. The Settings send key sends (Enter by
 default); every other Enter breaks a line natively. */}
        <textarea
          ref={textareaRef}
          name="new-chat-prompt"
          aria-label="What do you want to work on?"
          placeholder="What do you want to work on?"
          value={text}
          onChange={(event) => setText(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return
            if (isSendEvent(sendKey, event)) {
              event.preventDefault()
              // A key held down is one press: it says yes to nothing that
              // came up since.
              if (!event.repeat) leave('create')
            }
          }}
          // A pasted screenshot or file attaches, as it does in the composer.
          onPaste={(event) => {
            const files = Array.from(event.clipboardData.files)
            if (files.length === 0) return
            event.preventDefault()
            void read(files)
          }}
          rows={6}
          className="min-h-44 w-full resize-none bg-transparent px-4 py-3 text-sm leading-6 text-foreground outline-none placeholder:text-ink-ghost"
        />

        {attachments.length > 0 ? (
          <ul
            aria-label="Attachments"
            className="flex flex-wrap gap-1.5 px-4 pb-2"
          >
            {attachments.map((attachment) => (
              <li key={attachment.id}>
                <AttachmentChip
                  attachment={attachment}
                  appearance="composer"
                  onRemove={(id) =>
                    setAttachments((current) =>
                      current.filter((item) => item.id !== id),
                    )
                  }
                />
              </li>
            ))}
          </ul>
        ) : null}

        {unread.length > 0 ? (
          <p role="alert" className="px-4 pb-2 text-xs text-alert">
            {`Couldn't read ${unread.join(', ')}, so ${
              unread.length === 1 ? "it isn't" : "they aren't"
            } attached. Attach ${
              unread.length === 1 ? 'it' : 'them'
            } again, or go on without.`}
          </p>
        ) : null}

        {projectCloneBanner ? (
          <div className="px-3">{projectCloneBanner}</div>
        ) : null}

        {/* How: the model, then the agent profile (the composer's order);
 then the composer's own tools — the mic, attach — and the one
 action. The row is the recording bar's containing block. */}
        <div className="new-chat-dialog-toolbar relative flex h-14 items-center justify-between gap-3 px-3">
          <div className="flex min-w-0 items-center gap-1">
            <ModelPicker
              value={model}
              options={modelOptions}
              thinkingLevel={thinkingLevel}
              onChange={(next, level) => {
                setModel(next)
                if (level !== undefined) setThinkingLevel(level)
              }}
              onThinkingLevelChange={setThinkingLevel}
              loading={catalogLoading}
              showRefresh={false}
              triggerAppearance="subtle"
              className="min-w-0 max-w-[18rem]"
            />
            <AgentProfilePicker
              systemPrompt={systemPrompt}
              onSystemPromptChange={setSystemPrompt}
              agentProfile={agentProfile}
              onAgentProfileChange={changeAgentProfile}
              preselectDefaultAgent
            />
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {actions}
            <AttachmentButton
              onFiles={(files) => {
                void read(files)
                textareaRef.current?.focus()
              }}
            />
            <Button
              type="button"
              onClick={() => leave('create')}
              disabled={!ready || leaving !== null}
              className="ml-1 pr-1.5"
            >
              Create
              {/* The send-key cap rides on the primary fill in its own ink. */}
              <span
                aria-hidden
                className="inline-flex h-5 min-w-5 items-center justify-center gap-0.5 rounded-md bg-primary-foreground/15 px-0.5 text-xs text-primary-foreground/80"
              >
                {sendModifiers.map((cap) => (
                  <span key={cap}>{cap}</span>
                ))}
                <CornerDownLeft className="size-4" />
              </span>
            </Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}
