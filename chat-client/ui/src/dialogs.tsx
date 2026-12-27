import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  Input,
  SearchField,
  Switch,
} from '@iii-dev/console-ui'
import { type FormEvent, type KeyboardEvent, type ReactNode, useId, useMemo, useState } from 'react'
import type { Conversation, Person } from './api'
import { Avatar } from './bits'
import { say } from './say'
import { useScreen } from './screen'

function useSubmit(onDone: () => void) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = (what: () => Promise<unknown>) => async (e: FormEvent) => {
    e.preventDefault()
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      await what()
      onDone()
    } catch (e) {
      setError(say(e))
    } finally {
      setBusy(false)
    }
  }
  return { busy, error, submit }
}

function Foot({
  error,
  busy,
  label,
  busyLabel,
  disabled,
  onCancel,
}: {
  error: string | null
  busy: boolean
  label: string
  busyLabel: string
  disabled: boolean
  onCancel: () => void
}) {
  return (
    <>
      {error ? (
        <p className="tc-form__error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="tc-form__foot">
        <Button onClick={onCancel} type="button" variant="secondary">
          Cancel
        </Button>
        <Button disabled={busy || disabled} type="submit" variant="primary">
          {busy ? busyLabel : label}
        </Button>
      </div>
    </>
  )
}

export function Field({
  label,
  hint,
  children,
}: {
  label: string
  hint?: ReactNode
  children: (id: string) => ReactNode
}) {
  const id = useId()
  return (
    <div className="tc-field">
      <label htmlFor={id}>{label}</label>
      {children(id)}
      {hint ? <p>{hint}</p> : null}
    </div>
  )
}

export const NAME_LENGTH = 60
/** A channel's name as it is typed. */
export const channelName = (typed: string) => typed.toLowerCase().replace(/^#/, '').replace(/\s+/g, '-')
export const isName = (name: string) => /[\p{L}\p{N}]/u.test(name)

/** Enter on a switch sends its form, as in any other field; the space key turns it. */
export const enterSubmits = (e: KeyboardEvent<HTMLElement>) => {
  if (e.key !== 'Enter') return
  e.preventDefault()
  e.stopPropagation()
  e.currentTarget.closest('form')?.requestSubmit()
}

/** The people to choose from, with those who can not be chosen and why. */
function PeoplePicker({
  people,
  value,
  onChange,
  why,
  autoFocus,
}: {
  people: readonly Person[]
  value: readonly string[]
  onChange: (names: string[]) => void
  why: (person: Person) => string | null
  autoFocus?: boolean
}) {
  const [query, setQuery] = useState('')
  const found = useMemo(() => {
    const text = query.trim().toLowerCase()
    return people.filter((p) => p.name.toLowerCase().includes(text) || p.display_name.toLowerCase().includes(text))
  }, [people, query])
  const toggle = (name: string) => onChange(value.includes(name) ? value.filter((n) => n !== name) : [...value, name])
  return (
    <div className="tc-picker">
      {people.length > 6 ? (
        <SearchField
          aria-label="Find people"
          autoFocus={autoFocus}
          onChange={setQuery}
          onKeyDown={(e) => {
            if (e.key !== 'Enter') return
            e.preventDefault()
            const one = found.find((p) => !why(p))
            if (query && one) {
              toggle(one.name)
              setQuery('')
            }
          }}
          placeholder="Find people"
          value={query}
        />
      ) : null}
      <ul>
        {found.map((p) => {
          const reason = why(p)
          return (
            <li key={p.name}>
              <Checkbox
                checked={value.includes(p.name)}
                disabled={reason !== null}
                label={
                  <span className="tc-picker__person">
                    <Avatar person={p} size="sm" />
                    <span>
                      {p.display_name}
                      {p.me ? ' (you)' : ''}
                    </span>
                    {reason ? <small>{reason}</small> : null}
                  </span>
                }
                onChange={() => toggle(p.name)}
              />
            </li>
          )
        })}
        {found.length === 0 ? (
          <li className="tc-picker__none">{query ? `Nobody named “${query}”` : 'Nobody else is on the team yet'}</li>
        ) : null}
      </ul>
    </div>
  )
}

/** Private messages are locked for a person's machines, so they need to have opened the chat. */
const notHere = (p: Person) =>
  p.in_chat ? (p.key_changed ? 'security key changed' : null) : 'has not opened the chat yet'

export function NewChannel({ onClose, onMade }: { onClose: () => void; onMade: (c: Conversation) => void }) {
  const { model, people } = useScreen()
  const [name, setName] = useState('')
  const [topic, setTopic] = useState('')
  const [secret, setSecret] = useState(false)
  const [added, setAdded] = useState<string[]>([])
  const { busy, error, submit } = useSubmit(onClose)
  const others = people.filter((p) => p.active && !p.me)
  const why = (p: Person) => (secret ? notHere(p) : null)
  return (
    <Dialog onOpenChange={(open) => !open && onClose()} open>
      <DialogContent className="tc-dialog">
        <DialogTitle>New channel</DialogTitle>
        <DialogDescription>A place for one subject. Everyone on the team can find an open one.</DialogDescription>
        <form
          className="tc-form"
          onSubmit={submit(async () => {
            const people = added.filter((n) => others.some((p) => p.name === n && !why(p)))
            onMade(
              await model.call<Conversation>('conversation::create', {
                name,
                topic: topic.trim(),
                private: secret,
                people,
              }),
            )
          })}
        >
          <Field
            hint={name.length >= NAME_LENGTH ? `A name has up to ${NAME_LENGTH} letters.` : undefined}
            label="Name"
          >
            {(id) => (
              <Input
                autoComplete="off"
                autoFocus
                id={id}
                maxLength={NAME_LENGTH}
                onChange={(next) => setName(channelName(next))}
                placeholder="design"
                value={name}
              />
            )}
          </Field>
          <Field label="What it is for (optional)">
            {(id) => <Input autoComplete="off" id={id} maxLength={250} onChange={setTopic} value={topic} />}
          </Field>
          <label className="tc-switch" onKeyDownCapture={enterSubmits}>
            <span>
              <strong>Private</strong>
              <small>
                {secret
                  ? 'Only the people you add can see it, and it is encrypted. This cannot be changed later.'
                  : 'Off: everyone on the team can find, read and join it.'}
              </small>
            </span>
            <Switch aria-label="Private" checked={secret} onChange={(e) => setSecret(e.target.checked)} />
          </label>
          {others.length > 0 ? (
            <div className="tc-field">
              <span className="tc-field__label">{secret ? 'Who is in it' : 'Add people now (optional)'}</span>
              <PeoplePicker onChange={setAdded} people={others} value={added} why={why} />
            </div>
          ) : null}
          <Foot
            busy={busy}
            busyLabel="Creating…"
            disabled={!isName(name)}
            error={error}
            label="Create channel"
            onCancel={onClose}
          />
        </form>
      </DialogContent>
    </Dialog>
  )
}

export function NewDirect({ onClose, onMade }: { onClose: () => void; onMade: (c: Conversation) => void }) {
  const { model, people } = useScreen()
  const [chosen, setChosen] = useState<string[]>([])
  const { busy, error, submit } = useSubmit(onClose)
  const others = people.filter((p) => p.active)
  return (
    <Dialog onOpenChange={(open) => !open && onClose()} open>
      <DialogContent className="tc-dialog">
        <DialogTitle>New message</DialogTitle>
        <DialogDescription>To one person, or to several at once. Only they can read it.</DialogDescription>
        <form
          className="tc-form"
          onSubmit={submit(async () =>
            onMade(await model.call<Conversation>('conversation::open-direct', { people: chosen })),
          )}
        >
          <PeoplePicker
            autoFocus
            onChange={setChosen}
            people={others}
            value={chosen}
            why={(p) => (p.me ? null : notHere(p))}
          />
          <Foot
            busy={busy}
            busyLabel="Opening…"
            disabled={chosen.length === 0}
            error={error}
            label="Start"
            onCancel={onClose}
          />
        </form>
      </DialogContent>
    </Dialog>
  )
}

export function AddPeople({ conversation: c, onClose }: { conversation: Conversation; onClose: () => void }) {
  const { model, people } = useScreen()
  const [chosen, setChosen] = useState<string[]>([])
  const { busy, error, submit } = useSubmit(onClose)
  const others = people.filter((p) => p.active && !c.people.some((q) => q.name === p.name))
  return (
    <Dialog onOpenChange={(open) => !open && onClose()} open>
      <DialogContent className="tc-dialog">
        <DialogTitle>Add people to #{c.title}</DialogTitle>
        <DialogDescription>
          {c.kind === 'private'
            ? 'They will read what was said here before, too.'
            : 'They are told of new messages from now on.'}
        </DialogDescription>
        <form
          className="tc-form"
          onSubmit={submit(() => model.call('conversation::add', { conversation: c.id, people: chosen }))}
        >
          <PeoplePicker
            autoFocus
            onChange={setChosen}
            people={others}
            value={chosen}
            why={(p) => (c.kind === 'private' ? notHere(p) : null)}
          />
          <Foot
            busy={busy}
            busyLabel="Adding…"
            disabled={chosen.length === 0}
            error={error}
            label="Add"
            onCancel={onClose}
          />
        </form>
      </DialogContent>
    </Dialog>
  )
}
