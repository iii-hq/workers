/** The person's own agents: a message is given to one, and what it wrote waits over the field. It sends nothing. */

import { Button, IconButton, Input, StatusPanel } from '@iii-dev/console-ui'
import { errorCode } from '@iii-dev/console-ui/format'
import { ChevronLeft, ChevronRight, ShieldAlert, X } from '@iii-workers/icons'
import { type FormEvent, useEffect, useRef, useState } from 'react'
import type { Agents, Conversation, Held, MadeTicket, Message } from './api'
import { LEAVES_PRIVATE } from './api'
import { AgentFace } from './bits'
import { addThing, setDraft } from './drafts'
import { answersIn, chatOpener, type Errand, titleOf, useErrands } from './errands'
import { Field, Foot, FormDialog, useSubmit } from './form'
import { wordsOf } from './message-actions'
import { useChat } from './model'
import { plain } from './plain'
import { Text } from './rich'
import { say } from './say'
import { useScreen } from './screen'
import { ThingCard } from './things'

const YOURS = 'Your agent'

/**
 * The words of a private conversation leave it only after this was read. Whoever presses twice, or holds Enter, has not
 * read it: the yes is another button, where the one before was there is none, and the words themselves have the focus.
 */
function Leaves({
  words,
  yes,
  busy,
  error,
  onYes,
  onCancel,
}: {
  words: string
  yes: string
  busy: boolean
  error: string | null
  onYes: (e: FormEvent) => void
  onCancel: () => void
}) {
  const question = useRef<HTMLDivElement>(null)
  useEffect(() => question.current?.focus(), [])
  return (
    <>
      <div className="tc-leaves" ref={question} tabIndex={-1}>
        <StatusPanel
          className="tc-told"
          headline={words}
          icon={<ShieldAlert size={16} />}
          role="alert"
          variant="warn"
        />
      </div>
      {error ? (
        <p className="tc-form__error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="tc-form__foot" data-asks="">
        <Button disabled={busy} onClick={onYes} type="button" variant="primary">
          {yes}
        </Button>
        <Button onClick={onCancel} type="button" variant="secondary">
          Cancel
        </Button>
      </div>
    </>
  )
}
/** While it asks, Enter in a field above it is no answer. */
const noAnswer = (e: FormEvent) => {
  e.preventDefault()
  e.stopPropagation()
}

/** Asks the worker first: it knows what is private, and says who would read it. */
function useSure() {
  const [leaves, setLeaves] = useState<string | null>(null)
  const ask = async <T,>(call: (sure: { sure?: true }) => Promise<T>): Promise<T | null> => {
    try {
      return await call(leaves ? { sure: true } : {})
    } catch (error) {
      if (errorCode(error) !== LEAVES_PRIVATE) throw error
      setLeaves(say(error))
      return null
    }
  }
  return { leaves, ask }
}

/** The message that it is about, in one line. */
const About = ({ message: m }: { message: Message }) => (
  <p className="tc-quote tc-about">
    <strong className="tc-quote__from">{m.app?.name ?? m.person.display_name}</strong>
    <span className="tc-quote__words">{plain(wordsOf(m)) || 'A file'}</span>
  </p>
)

export function GiveDialog({ message: m, onClose }: { message: Message; onClose: () => void }) {
  const { model } = useScreen()
  const [known, setKnown] = useState<Agents | null>(null)
  const [agent, setAgent] = useState('')
  const [what, setWhat] = useState('')
  const { leaves, ask } = useSure()
  const { busy, error, submit } = useSubmit(() => {})
  const [unread, setUnread] = useState<string | null>(null)
  useEffect(() => {
    let here = true
    model.call<Agents>('agent::list').then(
      (answer) => here && setKnown(answer),
      (e) => here && setUnread(say(e)),
    )
    return () => {
      here = false
    }
  }, [model])
  const choices =
    known && !known.why ? [{ id: '', name: YOURS, about: 'With the model of your chats' }, ...known.agents] : []
  const give = async () => {
    const place = { conversation: m.conversation, thread: answersIn(m) }
    const before = (await model.errands.held(place).catch(() => [])).map((h) => h.id)
    const given = await ask((sure) =>
      model.call<{ session: string }>('agent::give', {
        message: m.id,
        ...(agent ? { agent } : {}),
        ...(what.trim() ? { say: what.trim() } : {}),
        ...sure,
      }),
    )
    if (!given) return
    const { name = YOURS } = choices.find((a) => a.id === agent) ?? {}
    model.errands.add({ session: given.session, name, before, ...place })
    onClose()
  }
  return (
    <FormDialog
      about="It reads this message and those around it, and writes an answer for you. You send it, change it or drop it."
      onClose={onClose}
      onSubmit={leaves ? noAnswer : submit(give)}
      title="Give it to an agent"
    >
      <About message={m} />
      {known?.why || unread ? (
        <p className="tc-form__error" role="alert">
          {known?.why || unread}
        </p>
      ) : null}
      {choices.length > 1 ? (
        <fieldset className="tc-agents">
          <legend className="tc-field__label">Which one</legend>
          <div>
            {choices.map((a) => (
              <label key={a.id}>
                <input checked={agent === a.id} name="agent" onChange={() => setAgent(a.id)} type="radio" />
                <AgentFace size="sm" />
                <span>
                  <b>{a.name}</b>
                  {a.about ? <small>{a.about}</small> : null}
                </span>
              </label>
            ))}
          </div>
        </fieldset>
      ) : null}
      <Field label="What it should do (optional)">
        {(id) => (
          <Input
            autoFocus={matchMedia('(pointer: fine)').matches}
            id={id}
            maxLength={2000}
            onChange={setWhat}
            placeholder="Write the answer"
            value={what}
          />
        )}
      </Field>
      {leaves ? (
        <Leaves
          busy={busy}
          error={error}
          onCancel={onClose}
          onYes={submit(give)}
          words={leaves}
          yes={busy ? 'Giving it…' : 'Give it anyway'}
        />
      ) : (
        <Foot
          busy={busy}
          busyLabel="Giving it…"
          disabled={!known || !!known.why}
          error={error}
          label="Give it"
          onCancel={onClose}
        />
      )}
    </FormDialog>
  )
}

export function TicketDialog({
  message: m,
  place,
  onClose,
}: {
  message: Message
  /** The conversation or the thread that its card can go to. */
  place: string
  onClose: () => void
}) {
  const { model } = useScreen()
  const [title, setTitle] = useState(() => titleOf(m))
  const [made, setMade] = useState<MadeTicket | null>(null)
  const { leaves, ask } = useSure()
  const { busy, error, submit } = useSubmit(() => {})
  const make = async () => {
    const ticket = await ask((sure) =>
      model.call<MadeTicket>('ticket::make', { message: m.id, title: title.trim(), ...sure }),
    )
    if (ticket) setMade(ticket)
  }
  if (made)
    return (
      <FormDialog
        about="The words of the message are in it, and a link to it."
        onClose={onClose}
        onSubmit={submit(async () => {
          addThing(place, made.thing)
          onClose()
        })}
        title={`${made.key} is made`}
      >
        <ThingCard thing={made.thing} />
        {error ? (
          <p className="tc-form__error" role="alert">
            {error}
          </p>
        ) : null}
        <div className="tc-form__foot">
          <Button autoFocus onClick={onClose} type="button" variant="secondary">
            Done
          </Button>
          <Button type="submit" variant="primary">
            Put it in a message
          </Button>
        </div>
      </FormDialog>
    )
  return (
    <FormDialog
      about="A ticket in Kanban, with the words of this message and a link to it."
      onClose={onClose}
      onSubmit={leaves ? noAnswer : submit(make)}
      title="Make a ticket of it"
    >
      <Field label="Title">
        {(id) => <Input autoFocus id={id} maxLength={200} onChange={setTitle} value={title} />}
      </Field>
      {leaves ? (
        <Leaves
          busy={busy || !title.trim()}
          error={error}
          onCancel={onClose}
          onYes={submit(make)}
          words={leaves}
          yes={busy ? 'Making it…' : 'Make it anyway'}
        />
      ) : (
        <Foot
          busy={busy}
          busyLabel="Making it…"
          disabled={!title.trim()}
          error={error}
          label="Make it"
          onCancel={onClose}
        />
      )}
    </FormDialog>
  )
}

/** What waits in a place for the person to send. It comes by itself, and again once the connection is back. */
function useHeld(conversation: string, thread: string | undefined) {
  const { model } = useScreen()
  const connected = useChat(model, (s) => s.connected)
  const [held, setHeld] = useState<readonly Held[]>([])
  useEffect(() => {
    if (!connected) return
    let turn = 0
    // The last one asked for is the newest, whatever order they come in.
    const look = () => {
      const mine = ++turn
      model.errands.held({ conversation, thread: thread ?? null }).then(
        (held) => mine === turn && setHeld(held),
        () => {},
      )
    }
    look()
    const off = model.onEvent((event) => {
      if (event.type === 'held' && event.conversation === conversation && event.thread === (thread ?? null)) look()
    })
    return () => {
      turn = -1
      off()
    }
  }, [model, connected, conversation, thread])
  return [held, setHeld] as const
}

/** Over the field: what an agent wrote for the person, one at a time, and those that still work. */
export function FromAgents({
  conversation: c,
  thread,
  onSent,
  mayTell,
  onChange,
}: {
  conversation: Conversation
  thread?: string
  onSent: () => void
  /** Whoever tells many people at once is asked before. */
  mayTell: (words: string) => Promise<boolean>
  /** Its words go into the field. */
  onChange: (words: string) => void
}) {
  const { model, act } = useScreen()
  const [held, setHeld] = useHeld(c.id, thread)
  const [at, setAt] = useState(0)
  const [busy, setBusy] = useState(false)
  const errands = useErrands(model.errands, c.id, thread)
  const here = Math.min(at, held.length - 1)
  const one = held[here]
  // Its words stand here now: there is nothing more to say of it.
  const seen = errands.find((e) => e.state === 'wrote' && e.thread === (thread ?? null))?.session
  useEffect(() => {
    if (seen && held.length > 0) model.errands.forget(seen)
  }, [seen, held.length, model])

  const end = async (what: 'send' | 'drop' | 'change') => {
    if (!one || busy) return
    if (what === 'send' && !(await mayTell(one.text))) return
    setBusy(true)
    const done = await act(async () => {
      if (what === 'change') onChange(one.text)
      await model.call(what === 'send' ? 'held::send' : 'held::drop', { id: one.id })
    })
    setBusy(false)
    if (!done) return
    setHeld((all) => all.filter((h) => h.id !== one.id))
    if (what === 'send') onSent()
  }
  return (
    <>
      {errands
        .filter((e) => e.session !== seen)
        .map((errand) => (
          <AtWork errand={errand} key={errand.session} thread={thread} />
        ))}
      {one ? (
        <section aria-label={`${one.by} wrote this for you`} className="tc-held">
          <AgentFace />
          <div>
            <div className="tc-held__top">
              <p role="status">
                <b>{one.by}</b> wrote this for you
              </p>
              {held.length > 1 ? (
                <span className="tc-held__turn">
                  <IconButton disabled={here === 0} label="The one before" onClick={() => setAt(here - 1)} size="xs">
                    <ChevronLeft size={16} />
                  </IconButton>
                  {here + 1} of {held.length}
                  <IconButton
                    disabled={here === held.length - 1}
                    label="The next one"
                    onClick={() => setAt(here + 1)}
                    size="xs"
                  >
                    <ChevronRight size={16} />
                  </IconButton>
                </span>
              ) : null}
            </div>
            <div className="tc-held__words">
              <Text text={one.text} whole />
            </div>
            <div className="tc-held__ends">
              <button className="tc-press" data-main="" disabled={busy} onClick={() => void end('send')} type="button">
                Send it
              </button>
              <button className="tc-press" disabled={busy} onClick={() => void end('change')} type="button">
                Change it
              </button>
              <button className="tc-press" data-quiet="" disabled={busy} onClick={() => void end('drop')} type="button">
                Drop it
              </button>
            </div>
          </div>
        </section>
      ) : null}
    </>
  )
}

const SAYS: Record<Errand['state'], string> = {
  works: 'is writing an answer for you',
  wrote: 'wrote an answer for you in the thread',
  done: 'is done, and left no answer here',
  failed: 'stopped before it had an answer',
}

function AtWork({ errand: e, thread }: { errand: Errand; thread?: string }) {
  const { host, model, openThread } = useScreen()
  const open = chatOpener(host, location.hash)
  const { thread: there } = e
  const elsewhere = there !== null && there !== thread
  return (
    <p className="tc-line tc-line--agent" role="status">
      <AgentFace size="xs" />
      <span>
        <strong>{e.name}</strong> {SAYS[e.state]}
        {elsewhere && e.state === 'works' ? ', in the thread' : null}
      </span>
      {elsewhere && e.state === 'wrote' ? (
        <button
          className="tc-link"
          onClick={() => {
            model.errands.forget(e.session)
            openThread(there)
          }}
          type="button"
        >
          Open the thread
        </button>
      ) : open ? (
        <button className="tc-link" onClick={() => open(e.session)} type="button">
          Open its chat
        </button>
      ) : null}
      <IconButton label="Hide this" onClick={() => model.errands.forget(e.session)} size="xs">
        <X size={16} />
      </IconButton>
    </p>
  )
}

/** Puts words into the field of a place, after what is there. */
export const intoField = (place: string, words: string) =>
  setDraft(place, (d) => ({ ...d, text: d.text.trim() ? `${d.text.trimEnd()}\n\n${words}` : words }))
