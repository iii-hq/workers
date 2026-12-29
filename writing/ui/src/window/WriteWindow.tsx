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
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useRef, useState } from 'react'
import type { Kind, Project } from '../live'
import { placeOf } from '../places'
import { choices } from './kinds'
import { onOpenWindow } from './open'
import { useDraft } from './use-draft'

interface Found {
  kinds: Kind[]
  /** The places that have settings of their own. */
  places: string[]
  projects: Project[]
}

async function find(iii: Host['iii']): Promise<Found> {
  const answer = await iii.call<{ kinds: Kind[]; places?: string[] }>('writing::kinds', {}, { timeoutMs: 15_000 })
  const places = answer.places ?? []
  // Only for the names of projects, so without a harness their ids stand there.
  const projects = places.some((scope) => scope.startsWith('project:'))
    ? await iii
        .call<{ projects: Project[] }>('harness::projects::list', { version: 2 }, { timeoutMs: 5_000 })
        .then((listed) => listed.projects)
        .catch(() => [])
    : []
  return { kinds: answer.kinds, places, projects }
}

/** Writes any kind of text from a note. It sends nothing: the text goes to the
    clipboard or into the chat's message box. */
export function WriteWindow({ host }: { host: Host }) {
  const [isOpen, setIsOpen] = useState(false)
  const [found, setFound] = useState<Found | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const [kind, setKind] = useState('email')
  const [scope, setScope] = useState<string>()
  const [note, setNote] = useState('')
  const [answering, setAnswering] = useState<string | null>(null)
  const [handed, setHanded] = useState<string | null>(null)
  const draft = useDraft(host.iii)
  const noteField = useRef<HTMLTextAreaElement>(null)
  const ids = useId()

  useEffect(
    () =>
      onOpenWindow((wanted) => {
        if (wanted) setKind(wanted)
        setHanded(null)
        setFailure(null)
        setIsOpen(true)
        find(host.iii).then(setFound, (error: unknown) => setFailure(errorMessage(error)))
      }),
    [host],
  )

  const { everyday, more } = choices(found?.kinds ?? [])
  const isKnown = [...everyday, ...more].some(({ id }) => id === kind)
  const canWrite = note.trim() !== '' && isKnown && !draft.isWriting
  const request = { kind, note, answering: answering ?? '', scope }
  const option = ({ id, label }: { id: string; label: string }) => ({ value: id, label })

  const copy = () => {
    navigator.clipboard.writeText(draft.text).then(
      () => setHanded('Copied'),
      () => setHanded("The browser didn't allow copying. Select the text and copy it yourself."),
    )
  }
  const compose = host.chat?.compose
  const intoTheChat = () => {
    if (compose?.({ text: draft.text }) === 'unavailable') return setHanded('No chat is open. Open one, then try again.')
    setIsOpen(false)
  }

  return (
    <Dialog open={isOpen} onOpenChange={setIsOpen}>
      <DialogContent className="writing-ui-window" initialFocus={noteField}>
        <DialogTitle>Write a text</DialogTitle>
        <DialogDescription>Say in a few words what it should say. Nothing is sent.</DialogDescription>
        {failure ? <StatusPanel variant="warn" headline="The kinds of text couldn't be loaded" detail={failure} /> : null}
        <div className="writing-ui-window-choices">
          <Select
            aria-label="Kind of text"
            value={isKnown ? kind : undefined}
            placeholder={found ? 'Choose a kind' : 'Loading…'}
            groups={[
              { label: 'Everyday', options: everyday.map(option) },
              ...(more.length > 0 ? [{ label: 'From your workers', options: more.map(option) }] : []),
            ]}
            onChange={setKind}
          />
          {found && found.places.length > 0 ? (
            <Select
              aria-label="Where it belongs"
              value={scope}
              placeholder="Your usual settings"
              allowEmpty
              emptyLabel="Your usual settings"
              onClear={() => setScope(undefined)}
              options={found.places.map((place) => ({ value: place, label: placeOf(place, found.projects).name }))}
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
            void draft.generate(request)
          }}
        />
        {answering === null ? (
          <Button type="button" variant="ghost" size="sm" className="writing-ui-start" onClick={() => setAnswering('')}>
            It answers somebody
          </Button>
        ) : (
          <>
            <label htmlFor={`${ids}-answering`}>The text it answers</label>
            <ShadcnTextarea
              id={`${ids}-answering`}
              rows={3}
              value={answering}
              onChange={({ target }) => setAnswering(target.value)}
            />
          </>
        )}
        {draft.text || draft.canUndo ? (
          <>
            <label htmlFor={`${ids}-text`}>The text</label>
            <ShadcnTextarea
              id={`${ids}-text`}
              rows={8}
              value={draft.text}
              // Typing now would be lost with the answer.
              readOnly={draft.isWriting}
              onChange={({ target }) => {
                draft.type(target.value)
                setHanded(null)
              }}
            />
          </>
        ) : null}
        <div className="writing-ui-window-row">
          {draft.isWriting ? (
            <Button type="button" variant="secondary" onClick={draft.stop}>
              Stop
            </Button>
          ) : draft.text ? (
            <>
              <Button type="button" variant="secondary" disabled={!canWrite} onClick={() => void draft.generate(request, 'again')}>
                Try again
              </Button>
              <Button type="button" variant="secondary" disabled={!canWrite} onClick={() => void draft.generate(request, 'shorter')}>
                Shorter
              </Button>
            </>
          ) : (
            <Button type="button" variant="primary" disabled={!canWrite} onClick={() => void draft.generate(request)}>
              Generate
            </Button>
          )}
          {draft.canUndo ? (
            <Button type="button" variant="ghost" disabled={draft.isWriting} onClick={draft.undo}>
              Undo
            </Button>
          ) : null}
          <span className="writing-ui-window-said" role="status">
            {draft.isWriting ? 'Writing…' : (handed ?? (draft.model ? `Written by ${draft.model}` : draft.said))}
          </span>
        </div>
        {draft.error ? (
          <p className="writing-ui-window-error" role="alert">
            {draft.error}
          </p>
        ) : null}
        {draft.text && !draft.isWriting ? (
          <div className="writing-ui-window-row">
            {compose ? (
              <Button type="button" variant="primary" onClick={intoTheChat}>
                Into the chat
              </Button>
            ) : null}
            <Button type="button" variant={compose ? 'secondary' : 'primary'} onClick={copy}>
              Copy
            </Button>
            <Button
              type="button"
              variant="ghost"
              onClick={() => {
                draft.clear()
                setNote('')
                setAnswering(null)
                setHanded(null)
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
