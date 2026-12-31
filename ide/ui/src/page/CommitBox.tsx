/* The commit box under the change tree: Amend, recent messages, Generate
   (with a menu naming the model and instructions it uses), the message,
   a line summing up what is ticked, with Shorter, Try again and Undo once a
   message was written, and Commit / Commit and push with the
   commit options (sign-off, Git hooks, author) behind the gear. */

import type { Host } from '@iii-dev/console-ui'
import {
  Button,
  Checkbox,
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  StatusDot,
  StatusPanel,
  Tooltip,
  TooltipContent,
  TooltipTrigger,
  WorkerConfigurationDialog,
} from '@iii-dev/console-ui'
import {
  Check,
  CircleAlert,
  History,
  Settings,
  Sparkles,
  Square,
  TriangleAlert,
} from '@iii-workers/icons'
import { type Ref, useEffect, useRef, useState } from 'react'
import { changeSummary } from './commit-tree'
import { CONFIGURATION_ID, GenerateOptions } from './GenerateOptions'
import { gitHeadMessage, gitRecentMessages } from './git-log'
import { type MessageVersions, NO_MESSAGE, stepBack, typed, written } from './message-versions'
import { TextDialog } from './TextDialog'
import { type MessageChange, modelLabel, useCommitMessage } from './use-commit-message'
import { createPaneMemory, paneFolderKey } from './pane-memory'
import type { SourceControlState } from './use-source-control'

/** The subject length git tooling and most reviewers expect. */
const SUBJECT_LIMIT = 72

/** What the box held when it last unmounted (another Source Control tab or
    sidebar view, or the page remounting), per pane and folder. In memory
    only (`pane-memory.ts`): a message or author is not for saving. */
interface CommitDraft {
  versions: MessageVersions
  amend: boolean
  amendSeed: string | null
  signOff: boolean
  runHooks: boolean
  author: string
  /** The branch the message was written on: another one starts afresh. */
  branch: string | null
}

const commitDrafts = createPaneMemory<CommitDraft>()
/** The box opened last for each draft: what is in it by now is that one's. */
const lastBoxes = createPaneMemory<object>()

interface CommitBoxProps {
  host: Host
  root: string | null
  conversationId?: string | null
  /** The pane; with no key nothing is kept. */
  memoryKey?: string
  scm: SourceControlState
  /** The message field, for "Commit file…" to move to. */
  messageRef?: Ref<HTMLTextAreaElement>
}

export function CommitBox({ host, root, conversationId, memoryKey, scm, messageRef }: CommitBoxProps) {
  const draftKey = memoryKey === undefined ? null : paneFolderKey(memoryKey, root)
  const [kept] = useState(() => (draftKey === null ? undefined : commitDrafts.read(draftKey)))
  const [versions, setVersions] = useState(kept?.versions ?? NO_MESSAGE)
  const message = versions.text
  /** The model that wrote what stands in the field: it got the changes. */
  const [writer, setWriter] = useState<string | null>(null)
  const setMessage = (text: string) => {
    setVersions((current) => typed(current, text))
    setWriter(null)
  }
  const [amend, setAmend] = useState(kept?.amend ?? false)
  const [amendSeed, setAmendSeed] = useState<string | null>(kept?.amendSeed ?? null)
  const [signOff, setSignOff] = useState(kept?.signOff ?? false)
  const [runHooks, setRunHooks] = useState(kept?.runHooks ?? true)
  const [author, setAuthor] = useState(kept?.author ?? '')
  const [authorOpen, setAuthorOpen] = useState(false)
  const [recent, setRecent] = useState<string[] | null>(null)
  /** The change asked for last, for Retry. */
  const [asked, setAsked] = useState<MessageChange>()
  /** What happened to the message, for a screen reader. */
  const [said, setSaid] = useState('')
  const [settingsOpen, setSettingsOpen] = useState(false)
  const gen = useCommitMessage(host, root, conversationId)

  // A branch switch starts a fresh message (adjusted during render) — one
  // made while the box was away too, against the branch it was kept on.
  // A branch not read yet (null: the page just mounted) is no switch.
  const [branchSeen, setBranchSeen] = useState(kept ? kept.branch : scm.branch)
  if (scm.branch !== null && branchSeen !== scm.branch) {
    setBranchSeen(scm.branch)
    if (branchSeen !== null) {
      setMessage('')
      setAmend(false)
    }
  }

  // Kept as it changes (a map write, no render); an empty box keeps nothing.
  useEffect(() => {
    if (draftKey === null) return
    const noMessage = versions.text === '' && versions.earlier.length === 0
    const blank = noMessage && !amend && !signOff && runHooks && author === ''
    if (blank) commitDrafts.forget(draftKey)
    else commitDrafts.write(draftKey, { versions, amend, amendSeed, signOff, runHooks, author, branch: branchSeen })
  }, [draftKey, versions, amend, amendSeed, signOff, runHooks, author, branchSeen])

  // A message for the branch before is not one for this one.
  const { stop } = gen
  const branchBefore = useRef(branchSeen)
  useEffect(() => {
    if (branchBefore.current !== null && branchBefore.current !== branchSeen) stop()
    branchBefore.current = branchSeen
  }, [branchSeen, stop])

  const away = useRef(false)
  useEffect(() => {
    away.current = false
    if (draftKey !== null) lastBoxes.write(draftKey, away)
    return () => {
      away.current = true
    }
  }, [draftKey])

  const writing = gen.state.phase === 'writing'
  const ticked = scm.included
  const summary = changeSummary(ticked)
  const subject = message.split('\n')[0]
  const customOptions = signOff || !runHooks || author.trim() !== ''
  const canCommit = !scm.busy && !writing && message.trim() !== '' && (ticked.length > 0 || amend)

  const toggleAmend = async (next: boolean) => {
    setAmend(next)
    if (next && message.trim() === '' && root !== null) {
      const seed = await gitHeadMessage(host, root)
      if (seed !== null) {
        setMessage(seed)
        setAmendSeed(seed)
      }
    } else if (!next && amendSeed !== null && message === amendSeed) {
      setMessage('')
      setAmendSeed(null)
    }
  }

  /** The page was left while the message was written: it waits in the box,
      unless that was opened again meanwhile. */
  const keepForReturn = (text: string) => {
    if (draftKey === null || lastBoxes.read(draftKey) !== away) return
    const blank = { amend: false, amendSeed: null, signOff: false, runHooks: true, author: '' }
    const left = commitDrafts.read(draftKey) ?? { ...blank, versions: NO_MESSAGE, branch: branchSeen }
    if (left.branch !== branchSeen) return
    commitDrafts.write(draftKey, { ...left, versions: written(left.versions, text) })
  }

  const generate = async (change?: MessageChange) => {
    setAsked(change)
    setSaid('')
    const revision = change && message.trim() !== '' ? { previous: message, change } : undefined
    const out = await gen.generate(ticked, revision)
    if (out === null) return
    if (away.current) return keepForReturn(out.message)
    setVersions((current) => written(current, out.message))
    setWriter(out.model || null)
    setSaid('Message written')
  }

  const undo = (button: HTMLButtonElement) => {
    const back = stepBack(versions)
    setVersions(back)
    setWriter(null)
    setSaid(back.own ? 'Your own text is back' : `Earlier version is back, ${back.earlier.length} more to undo`)
    // Undo leaves with the last step, and must not take the focus with it.
    if (back.earlier.length === 0) button.form?.querySelector('textarea')?.focus()
  }

  const submit = async (push: boolean) => {
    if (!canCommit) return
    const ok = await scm.commit({ message, amend, signOff, noVerify: !runHooks, author, push })
    if (ok) {
      setVersions(NO_MESSAGE)
      setWriter(null)
      setAmend(false)
      setAmendSeed(null)
    }
  }

  const generateTitle =
    ticked.length === 0
      ? 'Tick the changes to describe'
      : `Write a message for ${summary}${gen.model ? ` with ${modelLabel(gen.model)}` : ''}`

  /** A quiet button on the status line. It stays while a message is written,
      so that it keeps its place and the focus. */
  const link = (label: string, enabled: boolean, onPress: (button: HTMLButtonElement) => void) => (
    <button
      type="button"
      className="shui-commit-link"
      aria-disabled={!enabled || undefined}
      onClick={(event) => {
        if (enabled) onPress(event.currentTarget)
      }}
    >
      {label}
    </button>
  )
  const canWrite = !writing && !scm.busy && ticked.length > 0
  const hasLinks = !versions.own || versions.earlier.length > 0

  return (
    <form
      className="shui-commit-box"
      aria-label="Commit"
      onSubmit={(event) => {
        event.preventDefault()
        void submit(false)
      }}
    >
      <div className="shui-commit-bar">
        <Checkbox
          label="Amend"
          checked={amend}
          disabled={scm.busy || writing}
          onChange={(event) => void toggleAmend(event.currentTarget.checked)}
        />
        <DropdownMenu
          onOpenChange={(open) => {
            if (open && root !== null) void gitRecentMessages(host, root).then(setRecent)
          }}
        >
          <DropdownMenuTrigger asChild>
            <IconButton label="Recent messages" disabled={writing}>
              <History aria-hidden />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="shui-commit-menu">
            <DropdownMenuGroup>
              <DropdownMenuLabel>Recent messages</DropdownMenuLabel>
              {recent === null ? (
                <DropdownMenuItem disabled>Reading history…</DropdownMenuItem>
              ) : recent.length === 0 ? (
                <DropdownMenuItem disabled>No commits of yours yet</DropdownMenuItem>
              ) : (
                recent.map((text) => (
                  <DropdownMenuItem key={text} title={text} onSelect={() => setMessage(text)}>
                    <span className="shui-commit-menu-text">{text.split('\n')[0]}</span>
                  </DropdownMenuItem>
                ))
              )}
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
        <span className="spacer" />
        {writing ? (
          <Button type="button" variant="ghost" size="sm" className="shui-generate stop" onClick={gen.stop}>
            <Square aria-hidden />
            Stop
          </Button>
        ) : (
          <span className="shui-generate-split">
            <Tooltip>
              <TooltipTrigger
                render={
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className="shui-generate"
                    disabled={ticked.length === 0 || scm.busy}
                    aria-description={generateTitle}
                    onClick={() => void generate()}
                  >
                    <Sparkles aria-hidden />
                    Generate
                  </Button>
                }
              />
              <TooltipContent>{generateTitle}</TooltipContent>
            </Tooltip>
            <GenerateOptions
              host={host}
              config={gen.config}
              onReload={gen.loadConfig}
              onOpenSettings={() => setSettingsOpen(true)}
            />
          </span>
        )}
      </div>

      {gen.state.phase === 'error' ? (
        <StatusPanel
          role="alert"
          variant={gen.state.noModel ? 'warn' : 'alert'}
          icon={gen.state.noModel ? <TriangleAlert aria-hidden /> : <CircleAlert aria-hidden />}
          headline={gen.state.noModel ? 'No model available' : "Couldn't write a message"}
          detail={
            gen.state.noModel
              ? 'Sign in to a provider, pick a model in Settings › IDE › Commit messages, or try again later.'
              : gen.state.message
          }
          action={
            gen.state.noModel ? (
              <Button type="button" variant="pill" size="sm" onClick={() => setSettingsOpen(true)}>
                Open settings
              </Button>
            ) : (
              <Button type="button" variant="pill" size="sm" onClick={() => void generate(asked)}>
                Retry
              </Button>
            )
          }
        />
      ) : null}

      <textarea
        ref={messageRef}
        className="shui-commit-message"
        aria-label="Commit message"
        placeholder={`Commit message (${navigator.platform.includes('Mac') ? '⌘' : 'Ctrl+'}Enter to commit)`}
        rows={5}
        spellCheck
        value={message}
        readOnly={writing}
        aria-busy={writing}
        onChange={(event) => {
          setMessage(event.target.value)
          setSaid('')
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
            event.preventDefault()
            void submit(false)
          }
        }}
      />

      <div className="shui-commit-status">
        {gen.state.phase === 'writing' ? (
          <>
            <StatusDot tone="accent" pulse />
            <span className="shui-commit-writing">
              {hasLinks ? 'Writing…' : `Writing from ${gen.state.files} ${gen.state.files === 1 ? 'file' : 'files'}`}
            </span>
          </>
        ) : (
          <span className="shui-commit-summary num" title={summary || undefined}>
            {summary || 'Nothing selected'}
          </span>
        )}
        <span className="spacer" />
        {/* Undo comes first: it can appear without moving the others. */}
        {versions.earlier.length > 0
          ? link(versions.own ? 'Restore draft' : 'Undo', !writing && !scm.busy, undo)
          : null}
        {versions.own ? null : (
          <>
            {link('Shorter', canWrite, () => void generate('shorter'))}
            {link('Try again', canWrite, () => void generate('again'))}
          </>
        )}
        {writing && !hasLinks ? (
          gen.model ? (
            <span className="mono">{modelLabel(gen.model)}</span>
          ) : null
        ) : subject.length > 0 ? (
          <span
            className="mono num"
            data-over={subject.length > SUBJECT_LIMIT || undefined}
            title="Subject line length"
          >
            {subject.length}/{SUBJECT_LIMIT}
          </span>
        ) : null}
        <span className="shui-sr-only" role="status">
          {writing ? 'Writing a message' : said}
        </span>
      </div>

      {writer !== null && !writing ? <p className="shui-commit-writer">Written by {writer}</p> : null}

      {scm.note ? (
        <div className="shui-commit-note" data-failed={scm.note.failed || undefined} role="status">
          {scm.note.failed ? <CircleAlert aria-hidden /> : <Check aria-hidden />}
          <span>{scm.note.text}</span>
        </div>
      ) : null}

      <div className="shui-commit-actions">
        <Button type="submit" variant="primary" size="sm" disabled={!canCommit}>
          {amend ? 'Amend commit' : 'Commit'}
        </Button>
        <Button type="button" variant="pill" size="sm" disabled={!canCommit} onClick={() => void submit(true)}>
          {amend ? 'Amend and push' : 'Commit and push'}
        </Button>
        <span className="spacer" />
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label="Commit options" className="shui-commit-options" data-custom={customOptions || undefined}>
              <Settings aria-hidden />
            </IconButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" side="top" className="shui-commit-menu">
            <DropdownMenuGroup>
              <DropdownMenuLabel>Commit options</DropdownMenuLabel>
              <DropdownMenuCheckboxItem
                checked={signOff}
                onCheckedChange={setSignOff}
                onSelect={(event) => event.preventDefault()}
              >
                Sign-off
              </DropdownMenuCheckboxItem>
              <DropdownMenuCheckboxItem
                checked={runHooks}
                onCheckedChange={setRunHooks}
                onSelect={(event) => event.preventDefault()}
              >
                Run Git hooks
              </DropdownMenuCheckboxItem>
              <DropdownMenuItem onSelect={() => setAuthorOpen(true)}>
                <span className="shui-commit-menu-text">Author…</span>
                <span className="shui-commit-menu-meta">{author.trim() || 'from git config'}</span>
              </DropdownMenuItem>
            </DropdownMenuGroup>
            {customOptions ? (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  onSelect={() => {
                    setSignOff(false)
                    setRunHooks(true)
                    setAuthor('')
                  }}
                >
                  Reset to defaults
                </DropdownMenuItem>
              </>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      </div>

      <TextDialog
        open={authorOpen}
        title="Commit author"
        description="Overrides the author of the next commits made here. Leave empty to use git config."
        label="Author"
        placeholder="Name <email@example.com>"
        initial={author}
        allowEmpty
        confirmLabel="Use author"
        onCancel={() => setAuthorOpen(false)}
        onConfirm={(value) => {
          setAuthor(value)
          setAuthorOpen(false)
        }}
      />
      <WorkerConfigurationDialog
        configurationId={settingsOpen ? CONFIGURATION_ID : null}
        onClose={() => {
          setSettingsOpen(false)
          gen.loadConfig()
        }}
      />
    </form>
  )
}
