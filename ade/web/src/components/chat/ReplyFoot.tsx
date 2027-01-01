import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import {
  Copy,
  CornerDownLeft,
  Download,
  FileCode,
  FileIcon,
  FileText,
  Hash,
  MessageSquareQuote,
  MessagesSquare,
  TextCursorInput,
  Trash2,
} from '@iii-workers/icons'
import { useContext, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { AskInSideChatContext, SideChatRepliesContext } from '@/lib/chat-aside'
import { copyTextToClipboard } from '@/lib/clipboard'
import { useOpenMessageFile } from '@/lib/file-navigation'
import { harnessEntry } from '@/lib/harnesses'
import { rememberedProvider } from '@/lib/models-catalog'
import { connectionKindOf } from '@/lib/provider-connection'
import { entryIdOfMessage } from '@/lib/sessions/entry-mapper'
import {
  type ChangedFile,
  formatReplyClock,
  formatTurnDuration,
} from '@/lib/turn-summary'
import { type AssistantMessage, CATALOG_MODEL_KEY_SEP } from '@/types/chat'
import { CopyMessageButton, downloadReply } from './CopyMessageButton'
import { HarnessMark } from './HarnessMark'
import {
  MessageMenu,
  type MessageMenuAction,
  readableText,
  selectWords,
  type useMessageMenu,
  type WordsRef,
} from './MessageMenu'
import { ModelDetailsPopover } from './ModelDetailsPopover'
import { modelIdentityTitle } from './ModelIdentity'
import { ModelMark } from './ModelMark'
import { formatModelLabel, providerName } from './model-picker-presentation'
import { ReplyHarnessContext, replyRunsLabel } from './reply-harness'

/** How many file chips show before the rest fold into "+N more". */
const VISIBLE_FILE_CHIPS = 2

const FILE_CHIP_ICONS: [RegExp, typeof FileIcon][] = [
  [/\.(pdf|md|txt|docx?)$/i, FileText],
  [
    /\.(html?|json|jsx?|tsx?|mjs|cjs|css|ya?ml|toml|sh|py|rs|go|rb|java|kt|swift|sql)$/i,
    FileCode,
  ],
]

export type ReplyFootKind =
  /** The foot of the whole reply. */
  | 'full'
  /** Words the agent said on the way: no foot of their own, only the actions. */
  | 'part'

/**
 * What closes a reply: who ran it (harness, model, how long, when), a copy
 * button and a ⋯ with the rarer actions, and a chip per file the turn wrote.
 * All of it is always on show; a reader should not have to hunt for the
 * tools. Words said on the way to the answer have the same actions, under a
 * long press on a phone and beside the words for a mouse or a keyboard.
 */
export function ReplyFoot({
  message,
  copySource,
  agentName,
  turnDurationMs,
  changedFiles,
  menu,
  words,
  kind = 'full',
}: {
  message: AssistantMessage
  copySource?: string | (() => string)
  agentName?: string
  turnDurationMs: number | null
  changedFiles: ChangedFile[]
  menu: Omit<ReturnType<typeof useMessageMenu>, 'longPress'>
  words: WordsRef
  kind?: ReplyFootKind
}) {
  useDateTimeFormat()
  const sideChat = useContext(AskInSideChatContext)
  const sideReplies = useContext(SideChatRepliesContext)
  const fork = sideChat?.fork
  const forkHere = fork ? () => fork(entryIdOfMessage(message.id)) : undefined
  const runs = useReplyRuns(message)
  const took =
    turnDurationMs === null ? null : formatTurnDuration(turnDurationMs)
  const clock = formatReplyClock(message.createdAt)

  const actions: MessageMenuAction[] = []
  if (message.content) {
    actions.push({
      id: 'copy-text',
      label: 'Copy text',
      icon: <Copy aria-hidden />,
      run: () => void copyTextToClipboard(readableText(words.current)),
      touch: true,
    })
  }
  if (copySource !== undefined) {
    actions.push({
      id: 'copy-markdown',
      label: 'Copy as Markdown',
      icon: <Hash aria-hidden />,
      run: () =>
        void copyTextToClipboard(
          typeof copySource === 'function' ? copySource() : copySource,
        ),
      touch: true,
    })
  }
  if (message.content) {
    actions.push({
      id: 'select-text',
      label: 'Select text',
      icon: <TextCursorInput aria-hidden />,
      run: () => selectWords(words.current),
      afterClose: true,
      touch: true,
    })
  }
  if (sideReplies && message.content) {
    actions.push({
      id: 'bring-back',
      label: sideReplies.bringBackLabel,
      icon: <CornerDownLeft aria-hidden />,
      run: () => sideReplies.bringBack(message.content),
      touch: true,
      group: true,
    })
  }
  if (forkHere) {
    actions.push({
      id: 'side-chat',
      label: 'Side chat',
      icon: <MessagesSquare aria-hidden />,
      run: forkHere,
      touch: true,
      group: true,
    })
  }
  if (sideChat && message.content) {
    actions.push({
      id: 'ask-side-chat',
      label: 'Ask about this in side chat',
      icon: <MessageSquareQuote aria-hidden />,
      run: () =>
        sideChat.ask({
          messageId: message.id,
          text: message.content,
          agent: message.agent || agentName,
        }),
      group: !forkHere,
    })
  }
  actions.push({
    id: 'download',
    label: 'Download as Markdown',
    icon: <Download aria-hidden />,
    run: () => downloadReply(message),
  })

  const copy =
    copySource !== undefined ? (
      <Tooltip>
        <TooltipTrigger
          render={<CopyMessageButton text={copySource} label="Copy reply" />}
        />
        <TooltipContent side="top">Copy reply</TooltipContent>
      </Tooltip>
    ) : null
  const more = (
    <MessageMenu
      label="More reply actions"
      title="Reply"
      detail={[runs?.label, took, clock].filter(Boolean).join(' · ')}
      tooltip="More"
      actions={actions}
      {...menu}
    />
  )

  if (kind === 'part') {
    return (
      <div className="chat-message-aside-actions" data-reply-part-actions="">
        {copy}
        {more}
      </div>
    )
  }
  return (
    <footer className="chat-reply-footer" data-reply-footer="">
      <span className="chat-reply-line">
        <span className="chat-reply-meta" data-reply-meta="">
          {runs ? (
            <>
              {runs.details}
              <span aria-hidden>·</span>
            </>
          ) : null}
          {took !== null ? (
            <>
              <Tooltip>
                <TooltipTrigger render={<span>{took}</span>} />
                <TooltipContent side="top">
                  Time from your message to this reply
                </TooltipContent>
              </Tooltip>
              <span aria-hidden>·</span>
            </>
          ) : null}
          <Tooltip>
            <TooltipTrigger render={<span>{clock}</span>} />
            <TooltipContent side="top">When the reply landed</TooltipContent>
          </Tooltip>
        </span>
        <span className="chat-reply-tools">
          {copy}
          {forkHere ? (
            // Beside Copy where there is room; in the menu on a phone (§2.3.1).
            <Tooltip>
              <TooltipTrigger
                render={
                  <Pressable
                    aria-label="Side chat"
                    data-message-action="side-chat"
                    onClick={forkHere}
                  >
                    <MessagesSquare className="size-4 shrink-0" aria-hidden />
                  </Pressable>
                }
              />
              <TooltipContent side="top">Side chat</TooltipContent>
            </Tooltip>
          ) : null}
          {sideReplies && message.content ? (
            <Button
              type="button"
              variant="quiet"
              size="sm"
              data-bring-back=""
              onClick={() => sideReplies.bringBack(message.content)}
            >
              <CornerDownLeft className="size-4 shrink-0" aria-hidden />
              {sideReplies.bringBackLabel}
            </Button>
          ) : null}
          {more}
        </span>
      </span>
      {changedFiles.length > 0 ? <ChangedFiles files={changedFiles} /> : null}
    </footer>
  )
}

/**
 * Who ran a reply, as the foot says it: the harness's mark and "iii · Opus
 * 5.5", or the model alone on an engine without the harness catalogue. It
 * opens how that model is reached and paid for.
 */
function useReplyRuns(message: AssistantMessage) {
  const harness = useContext(ReplyHarnessContext)
  const { model } = message
  const providerId = message.provider || replyProvider(model)
  const provider = providerId ? rememberedProvider(providerId) : undefined
  const providerLabel = providerName(providerId, provider?.display_name)
  const name = model
    ? formatModelLabel(replyModelName(model, providerId))
    : null
  if (!harness && !name) return null
  const label = harness ? replyRunsLabel(harness, message) : (name ?? '')
  // A reply an earlier harness wrote wears that harness's mark.
  const ranBy =
    harness && harnessEntry(harness.catalog, message.agent || harness.id)
  const inner = (
    <>
      {ranBy ? (
        <HarnessMark harness={ranBy} className="size-3.5" />
      ) : (
        <ModelMark
          modelId={model}
          modelLabel={name}
          providerId={providerId}
          providerIconSvg={provider?.icon_svg}
          providerLabel={providerLabel ?? name ?? ''}
          className="size-3.5"
        />
      )}
      <span className="min-w-0 truncate">{label}</span>
    </>
  )
  if (!model || !name) {
    return {
      label,
      details: <span className="chat-reply-runs">{inner}</span>,
    }
  }
  // A reply records no account: the one in use now may not be the one that
  // answered (the chat or the global account changed since), so a past
  // reply names its provider and how it is paid for, never an account.
  const title = modelIdentityTitle({
    modelLabel: name,
    providerLabel,
    kind: connectionKindOf(providerId, provider),
    account: null,
  })
  return {
    label,
    details: (
      <span className="chat-reply-runs" title={`${title}\n${model}`}>
        <ModelDetailsPopover
          modelId={model}
          modelLabel={name}
          providerId={providerId}
          providerLabel={providerLabel}
          provider={provider}
          account={null}
          align="start"
        >
          {inner}
        </ModelDetailsPopover>
      </span>
    ),
  }
}

/** The files a reply's turn wrote: the first two, then "+N more" with the
 *  rest's totals, which unfolds. */
function ChangedFiles({ files }: { files: ChangedFile[] }) {
  const openFile = useOpenMessageFile()
  const [all, setAll] = useState(false)
  const open = openFile ? (path: string) => void openFile({ path }) : undefined
  const visible = all ? files : files.slice(0, VISIBLE_FILE_CHIPS)
  const folded = all ? [] : files.slice(VISIBLE_FILE_CHIPS)
  const additions = folded.reduce((n, f) => n + f.additions, 0)
  const deletions = folded.reduce((n, f) => n + f.deletions, 0)
  return (
    <span className="chat-reply-files">
      {visible.map((file) => {
        const Icon =
          file.kind === 'delete'
            ? Trash2
            : (FILE_CHIP_ICONS.find(([pattern]) =>
                pattern.test(file.name),
              )?.[1] ?? FileIcon)
        return (
          <Tooltip key={file.path}>
            <TooltipTrigger
              render={
                <Pressable
                  className="chat-reply-chip"
                  data-reply-file={file.path}
                  data-kind={file.kind}
                  onClick={() => open?.(file.path)}
                >
                  <Icon
                    aria-hidden
                    className="size-4 shrink-0 text-ink-faint"
                  />
                  <span className="chat-reply-chip__name">{file.name}</span>
                  <Lines
                    additions={file.additions}
                    deletions={file.deletions}
                  />
                </Pressable>
              }
            />
            <TooltipContent side="top">{file.path}</TooltipContent>
          </Tooltip>
        )
      })}
      {folded.length > 0 ? (
        <Tooltip>
          <TooltipTrigger
            render={
              <Pressable
                className="chat-reply-chip"
                data-reply-more-files={folded.length}
                onClick={() => setAll(true)}
              >
                <FileIcon
                  aria-hidden
                  className="size-4 shrink-0 text-ink-faint"
                />
                <span className="chat-reply-chip__name">
                  +{folded.length} more
                </span>
                <Lines additions={additions} deletions={deletions} />
              </Pressable>
            }
          />
          <TooltipContent side="top">
            {folded.map((f) => f.path).join('\n')}
          </TooltipContent>
        </Tooltip>
      ) : null}
    </span>
  )
}

function Lines({
  additions,
  deletions,
}: {
  additions: number
  deletions: number
}) {
  return (
    <>
      {additions > 0 ? (
        <span className="chat-reply-chip__stat" data-sign="plus">
          +{additions}
        </span>
      ) : null}
      {deletions > 0 ? (
        <span className="chat-reply-chip__stat" data-sign="minus">
          −{deletions}
        </span>
      ) : null}
    </>
  )
}

/** The model half of a reply's model id (`openrouter/aion-labs/aion-3.5` →
 *  `aion-3.5`, `openai-codex::gpt-5` → `gpt-5`). */
export function replyModelName(
  model: string,
  providerId: string | null,
): string {
  const keyed = model.split(CATALOG_MODEL_KEY_SEP)
  const bare =
    keyed.length > 1 ? keyed.slice(1).join(CATALOG_MODEL_KEY_SEP) : model
  const withoutProvider =
    providerId && bare.startsWith(`${providerId}/`)
      ? bare.slice(providerId.length + 1)
      : bare
  return withoutProvider.split('/').at(-1) || withoutProvider
}

/**
 * The provider that served a reply, from its model id's first segment
 * (`openrouter/aion-labs/aion-3.5` → `openrouter`), so the reply wears that
 * provider's logo rather than a letter tile. `null` for a bare model id.
 */
export function replyProvider(model: string | null | undefined): string | null {
  // A catalog key (`anthropic::claude-…`) names its provider before the `::`.
  const keyed = model?.indexOf(CATALOG_MODEL_KEY_SEP) ?? -1
  if (model && keyed > 0) return model.slice(0, keyed)
  const slash = model?.indexOf('/') ?? -1
  return model && slash > 0 ? model.slice(0, slash) : null
}
