import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type Host,
  Select,
  ShadcnTextarea,
  StatusPanel,
} from '@iii-dev/console-ui'
import { copyText, errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useRef, useState } from 'react'
import { type Found, find } from './find'
import { onOpenWindow } from './open'
import { useDraft } from './use-draft'

/** Writes a text from a note. It sends nothing: the text goes to the clipboard
    or into the message box of the open chat. */
export function WriteWindow({ host, conversationId }: { host: Host; conversationId?: string | null }) {
  const [isOpen, setIsOpen] = useState(false)
  const [found, setFound] = useState<Found | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const [kind, setKind] = useState('email')
  const [chosenScope, setScope] = useState<string>()
  const [note, setNote] = useState('')
  const [answering, setAnswering] = useState<string | null>(null)
  const noteField = useRef<HTMLTextAreaElement>(null)
  const lookup = useRef(0)
  const ids = useId()
  // One whose settings were removed meanwhile must not count unseen.
  const scope = found?.places.some(({ value }) => value === chosenScope) ? chosenScope : undefined
  const draft = useDraft(host.iii, { kind, scope, note, answering: answering ?? '' })

  useEffect(
    () =>
      onOpenWindow((wanted) => {
        if (wanted) setKind(wanted)
        setFailure(null)
        setFound(null)
        setIsOpen(true)
        const mine = ++lookup.current
        const last = (show: () => void) => {
          if (lookup.current === mine) show()
        }
        find(host.iii).then(
          (next) => last(() => setFound(next)),
          (error: unknown) => last(() => setFailure(errorMessage(error))),
        )
      }),
    [host],
  )

  const isKnown = found?.kinds.some(({ id }) => id === kind) ?? false
  const hasStyle = scope ? found?.styleByScope?.[scope] : found?.hasStyle
  const canWrite = note.trim() !== '' && isKnown && !draft.isWriting
  const text = draft.text ?? ''
  const hasText = text.trim() !== ''

  const latest = useRef(text)
  latest.current = text
  const copy = async () => {
    const isCopied = await copyText(text)
    // The clipboard has another text than the screen by now.
    if (latest.current !== text) return
    draft.say(isCopied ? 'Copied' : "The browser didn't allow it. Select the text and copy it yourself.")
  }
  const compose = host.chat?.compose
  const intoTheChat = () => {
    // Without the chat's id, the console would keep the text for whichever chat opens next.
    if (!conversationId || compose?.({ text, sessionId: conversationId }) === 'unavailable') {
      draft.say('No chat is open. Open one and try again, or copy the text.')
      return
    }
    setIsOpen(false)
  }

  return (
    <Dialog open={isOpen} onOpenChange={setIsOpen}>
      <DialogContent className="llmr-txt-window" initialFocus={noteField}>
        <DialogTitle>Write a text</DialogTitle>
        <DialogDescription>Write a note or paste a finished text. You decide what to send.</DialogDescription>
        {failure ? (
          <StatusPanel variant="warn" headline="The kinds of text couldn't be loaded" detail={failure} />
        ) : null}
        <div className="llmr-txt-window-row">
          <Select
            aria-label="Kind of text"
            value={isKnown ? kind : undefined}
            placeholder={found ? 'Choose a kind' : 'Loading…'}
            options={found?.kinds.map(({ id, label }) => ({ value: id, label }))}
            disabled={draft.isWriting}
            onChange={setKind}
          />
          {found && found.places.length > 0 ? (
            <Select
              aria-label="Whose settings count"
              value={scope}
              placeholder="Your usual settings"
              allowEmpty
              emptyLabel="Your usual settings"
              onClear={() => setScope(undefined)}
              options={found.places}
              disabled={draft.isWriting}
              onChange={setScope}
            />
          ) : null}
        </div>
        <label htmlFor={`${ids}-note`}>What do you want to say?</label>
        <ShadcnTextarea
          id={`${ids}-note`}
          ref={noteField}
          rows={3}
          value={note}
          onChange={({ target }) => setNote(target.value)}
          onKeyDown={(event) => {
            if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey) || !canWrite) return
            event.preventDefault()
            void draft.generate()
          }}
        />
        {answering === null ? (
          <Button type="button" variant="ghost" size="sm" className="llmr-txt-start" onClick={() => setAnswering('')}>
            It answers somebody
          </Button>
        ) : (
          <>
            <label htmlFor={`${ids}-answering`}>The text it answers</label>
            <ShadcnTextarea
              id={`${ids}-answering`}
              rows={3}
              // The button that opened it is gone.
              autoFocus
              value={answering}
              onChange={({ target }) => setAnswering(target.value)}
            />
          </>
        )}
        {draft.text === null ? null : (
          <>
            <label htmlFor={`${ids}-text`}>The text</label>
            <ShadcnTextarea
              id={`${ids}-text`}
              rows={8}
              value={text}
              // What is typed while it is written anew would stay in the version before.
              readOnly={draft.isWriting}
              onChange={({ target }) => draft.type(target.value)}
            />
          </>
        )}
        <div className="llmr-txt-window-row">
          {/* One button in all its states, so that it keeps the focus. */}
          <Button
            type="button"
            variant={hasText || draft.isWriting ? 'secondary' : 'primary'}
            disabled={!canWrite && !draft.isWriting}
            onClick={() => {
              if (draft.isWriting) draft.stop()
              else void draft.generate(draft.isCurrent && hasText ? 'again' : undefined)
            }}
          >
            {draft.isWriting ? 'Stop' : draft.isCurrent && hasText ? 'Try again' : 'Generate'}
          </Button>
          {draft.isCurrent && hasText ? (
            <Button
              type="button"
              variant="secondary"
              disabled={!canWrite}
              onClick={() => void draft.generate('shorter')}
            >
              Shorter
            </Button>
          ) : null}
          <Button
            type="button"
            variant="secondary"
            disabled={!canWrite || !hasStyle}
            aria-describedby={found && !hasStyle ? `${ids}-style` : undefined}
            onClick={() => void draft.generate('style')}
          >
            In my style
          </Button>
          {draft.canUndo || draft.canRedo ? (
            <>
              <Button type="button" variant="ghost" disabled={draft.isWriting || !draft.canUndo} onClick={draft.undo}>
                Undo
              </Button>
              <Button type="button" variant="ghost" disabled={draft.isWriting || !draft.canRedo} onClick={draft.redo}>
                Redo
              </Button>
            </>
          ) : null}
          <span className="llmr-txt-window-said" role="status">
            {draft.isWriting ? 'Writing…' : draft.said}
          </span>
        </div>
        {found && !hasStyle ? (
          <p id={`${ids}-style`} className="llmr-txt-quiet">
            To use In my style, add your style, an example or a word you never write in Settings › LLM Router › Titles
            and short texts.
          </p>
        ) : null}
        {draft.error ? (
          <p className="llmr-txt-window-error" role="alert">
            {draft.error}
          </p>
        ) : null}
        {hasText && !draft.isWriting ? (
          <div className="llmr-txt-window-row">
            {compose ? (
              <Button type="button" variant="primary" onClick={intoTheChat}>
                Into the chat
              </Button>
            ) : null}
            <Button type="button" variant={compose ? 'secondary' : 'primary'} onClick={() => void copy()}>
              Copy
            </Button>
            <Button
              type="button"
              variant="ghost"
              onClick={() => {
                draft.clear()
                setNote('')
                setAnswering(null)
                noteField.current?.focus()
              }}
            >
              Start over
            </Button>
          </div>
        ) : null}
      </DialogContent>
    </Dialog>
  )
}
