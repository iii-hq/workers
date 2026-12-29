/*! @license Copyright (c) 2026 T3 Tools Inc. MIT License, see harness/NOTICE. */

import { Button, type Host } from '@iii-dev/console-ui'
import { Check, Lock, Minus } from '@iii-workers/icons'
import {
  type FormEvent,
  Fragment,
  type ReactNode,
  type Ref,
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import type { AskEntry } from '../../lib/ask'
import {
  answerSecretAsk,
  askingHarness,
  endsAt,
  failureText,
  MAX_VALUE_BYTES,
  onceState,
  type SavedSecret,
  type SecretAsk,
  type SecretAskView,
  type SecretCommand,
  type SecretTarget,
  savedSecrets,
  secretOfEntry,
  secretTarget,
} from '../../lib/secret-ask'
import { useAskWatch, useSettlement } from '../use-settlement'
import { commandSize, commandWords, quoted, unusualWords } from './command-text'
import { onKeptKeys, tellChat } from './kept-keys'
import {
  chatOf,
  type FileTaker,
  noFile,
  SecretRequestAlert,
  SecretRequestBody,
  SecretRequestField,
  SecretRequestFrame,
  SecretRequestHeader,
  SecretRequestReason,
  SecretRequestSaved,
  useSecretRequestFilesStayOut,
  useSecretRequestPasteTarget,
} from './SecretRequestParts'
import { NOT_HANDED, NOT_SAVED, type OverState, saveForOnce } from './save'
import {
  type SecretRequestInput,
  secretRequestAnswerInput,
  secretRequestInputs,
  secretRequestValue,
} from './secretRequest'
import { TimeLeft } from './TimeLeft'

/** Why the card can't take a value now, or `null` when it can. */
type Blocked = 'loading' | 'no-store' | 'no-answer' | 'no-reader' | null

/** What a closed entry says, or `null` while it still takes an answer. */
function closedLabel(entry: AskEntry | null): string | null {
  switch (entry?.state) {
    case undefined:
      return 'closed'
    case 'open':
    case 'answering':
      return null
    case 'answered':
      return 'saved for this command, once'
    case 'dismissed':
      return 'declined'
    case 'expired':
      return 'not answered in time'
    case 'withdrawn':
      return entry?.withdraw?.reason === 'expired' ? 'not answered in time' : 'closed'
  }
}

function useConnected(host: Host): boolean {
  const [connected, setConnected] = useState(true)
  useEffect(() => host.iii.addConnectionStateListener((state) => setConnected(state === 'connected')), [host])
  return connected
}

export function SecretRequestCard(props: { readonly host: Host; readonly view: SecretAskView }) {
  const { host, view } = props
  const { entry, readFailed, read, acceptEntry } = useSettlement(host, view.sessionId, view.questionId)
  const item = secretOfEntry(entry)
  const connected = useConnected(host)
  const card = useRef<HTMLDivElement>(null)
  /** The card stands in a copy of the chat that asked. */
  const [inCopy, setInCopy] = useState(false)
  const [saved, setSaved] = useState(false)
  const [over, setOver] = useState<OverState | null>(null)
  const [note, setNote] = useState('')
  /** What the card showed when it refused a file while no form stood here to say so. */
  const [refusedAt, setRefusedAt] = useState('')
  const form = useRef<FileTaker>(null)
  /** What the person hears if the card closes over what the form holds: '' while
   *  it holds nothing of theirs. Never what it holds. */
  const [lost, setLost] = useState('')
  const [blocked, setBlocked] = useState<Blocked>('loading')
  /** What the harness answered for this card, and when its time is up here. */
  const [target, setTarget] = useState<(SecretTarget & { until?: number }) | null>(null)
  const [targetFailed, setTargetFailed] = useState(false)

  useLayoutEffect(() => {
    const chat = chatOf(card.current)?.getAttribute('data-chat-session-id')
    setInCopy(chat != null && chat !== view.sessionId)
  }, [view.sessionId])

  const closed = entry === undefined ? null : closedLabel(entry)
  const answering = entry?.state === 'answering'
  useAskWatch(host, view, closed === null, read)

  const requestId = target?.requestId
  const noReader = target?.reader === null
  const checks = useRef(0)
  const check = useCallback(async () => {
    if (requestId === undefined) return
    const mine = ++checks.current
    try {
      const state = await onceState(host.iii, requestId)
      if (mine !== checks.current) return
      // Saved before a reload or in another window, and the harness not told.
      if (state === 'saved' || state === 'used') setSaved(true)
      else if (state === 'expired' || state === 'forgotten') setOver(state)
      setBlocked(state === null ? 'no-store' : noReader ? 'no-reader' : null)
    } catch {
      if (mine === checks.current) setBlocked((current) => (current === null ? null : 'no-answer'))
    }
  }, [host, requestId, noReader])
  const checking = connected && entry != null && closed === null && !answering && !inCopy && over === null && !saved
  useEffect(() => {
    if (!checking) return
    void check()
    const onVisible = () => {
      if (document.visibilityState === 'visible') void check()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      checks.current += 1
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [checking, check])

  const { questionId, sessionId, turnId } = view
  const askedAt = entry?.asked_at
  const loading = checking && item !== null && target === null && !targetFailed
  useEffect(() => {
    if (!loading) return
    let live = true
    secretTarget(host.iii, { questionId, sessionId, turnId }).then(
      (next) => {
        if (live) setTarget({ ...next, until: endsAt(next.expiresAt, askedAt, Date.now()) })
      },
      () => {
        if (!live) return
        setTargetFailed(true)
        void read()
      },
    )
    return () => {
      live = false
    }
  }, [loading, host, questionId, sessionId, turnId, askedAt, read])

  // Saved: the harness hears it, again and again while the card is there.
  const telling = saved && entry != null && closed === null && !answering && !inCopy
  useEffect(() => {
    if (!telling || !connected) return
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    let wait = 2000
    const tell = async () => {
      try {
        const next = await answerSecretAsk(host.iii, { questionId, sessionId, turnId }, true)
        if (live && isEntry(next)) return acceptEntry(next)
      } catch {
        // Refused or lost: the entry says which.
      }
      if (!live) return
      await read()
      if (!live) return
      timer = setTimeout(() => void tell(), wait)
      wait = Math.min(wait * 2, 15_000)
    }
    void tell()
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [telling, connected, host, questionId, sessionId, turnId, acceptEntry, read])

  // Once it is closed, a file goes where it goes anywhere else in the chat.
  const takesFiles = closed === null
  const stage = [inCopy, entry === undefined, readFailed, item === null, saved, answering, over, targetFailed].join()
  useSecretRequestFilesStayOut(card, {
    enabled: takesFiles,
    refuse: () => (form.current ? form.current.refuse() : setRefusedAt(stage)),
    fill: (text) => form.current?.fill(text) ?? false,
  })

  const said = [note || lost, takesFiles && refusedAt === stage ? noFile(false) : ''].filter(Boolean).join(' ')
  let content: ReactNode
  if (closed !== null) {
    const answered = entry?.state === 'answered'
    const first = answered && lost && !note ? `Already answered. ${lost}` : said
    content = <Line icon={answered ? Check : Minus} label={item?.label} text={closed} note={first} />
  } else if (inCopy) {
    content = <Line icon={Lock} label={item?.label} text="answer it in the chat that asked" note={said} />
  } else if (entry === undefined) {
    content = (
      <Line
        icon={Lock}
        label={item?.label}
        text={readFailed ? 'could not be loaded' : 'loading…'}
        note={said}
        action={readFailed ? { label: 'Try again', run: () => void read() } : undefined}
      />
    )
  } else if (item === null) {
    content = <Line icon={Lock} text="can't be shown here. Reload the page, or update the console." note={said} />
  } else if (answering || (saved && over === null)) {
    // A save that arrives after the time was up is still told. Whether it counts, the entry says.
    content = <Line icon={Check} label={item.label} text={`${saved ? 'saved, ' : ''}telling the agent…`} note={said} />
  } else if (over !== null) {
    const text = over === 'expired' ? 'not answered in time' : 'closed'
    content = <Line icon={Minus} label={item.label} text={text} note={said} />
  } else if (targetFailed) {
    const action = { label: 'Try again', run: () => setTargetFailed(false) }
    content = <Line icon={Lock} label={item.label} text="its command could not be loaded" note={said} action={action} />
  } else {
    content = (
      <PendingSecretRequestForm
        files={form}
        host={host}
        view={view}
        item={item}
        target={target}
        blocked={blocked}
        connected={connected}
        onRetry={() => {
          if (!noReader) return void check()
          // Which worker runs commands is the harness's to say, once more.
          setBlocked('loading')
          setTarget(null)
        }}
        onLost={setLost}
        onSaved={(why) => {
          setNote(why ?? '')
          setLost('')
          setSaved(true)
        }}
        onDeclined={(next) => {
          setLost('')
          if (isEntry(next)) acceptEntry(next)
          else void read()
        }}
        onOver={(state) => {
          setOver(state)
          void read()
        }}
        onDoubt={() => void read()}
      />
    )
  }
  return (
    // Marks what is never meant for the message box: a console that takes typing
    // from anywhere in a chat leaves out what comes from in here.
    <div ref={card} data-private-entry="">
      {content}
    </div>
  )
}

/** What didn't go, if nothing did. */
const wasLost = (typed: boolean, chosen: boolean) =>
  [typed && NOT_SAVED, chosen && NOT_HANDED].filter(Boolean).join(' ')

function isEntry(value: unknown): value is AskEntry {
  return typeof value === 'object' && value !== null && typeof (value as { state?: unknown }).state === 'string'
}

function Line(props: {
  readonly icon: typeof Check
  readonly label?: string
  readonly text: string
  readonly note?: string
  readonly action?: { label: string; run: () => void }
}) {
  const Icon = props.icon
  return (
    <div className="harness-ui-secret-line">
      <Icon size={16} aria-hidden className="harness-ui-secret-line-icon" />
      <p role="status">
        {props.label ?? 'Secret'} · {props.text}
        {props.note ? `${/[.…]$/.test(props.text) ? '' : '.'} ${props.note}` : ''}
      </p>
      {props.action ? (
        <Button type="button" size="sm" variant="ghost" onClick={props.action.run}>
          {props.action.label}
        </Button>
      ) : null}
    </div>
  )
}

const BLOCKED_TEXT = {
  'no-store': failureText('function_not_found'),
  'no-answer': 'No answer from the secrets worker.',
  'no-reader': 'No worker here runs commands with a secret.',
} as const

function PendingSecretRequestForm(props: {
  readonly files: Ref<FileTaker>
  readonly host: Host
  readonly view: SecretAskView
  readonly item: SecretAsk
  /** `null` while it is loading. */
  readonly target: (SecretTarget & { until?: number }) | null
  readonly blocked: Blocked
  readonly connected: boolean
  readonly onRetry: () => void
  readonly onLost: (lost: string) => void
  readonly onSaved: (note?: string) => void
  readonly onDeclined: (entry: unknown) => void
  readonly onOver: (state: OverState) => void
  /** Something was refused or lost: the entry may have moved on. */
  readonly onDoubt: () => void
}) {
  const { item, target, blocked, connected } = props
  const until = target?.until
  const { iii } = props.host
  const formId = useId()
  const askerId = useId()
  const reasonId = useId()
  const commandId = useId()
  const goesToId = useId()
  const errorId = useId()
  const fileId = useId()
  const handsId = useId()
  const inputs = secretRequestInputs(item)
  // A lone field is labelled by what the card asks for, unless it has a label of its own.
  const multiple = item.fields.length > 1 || item.fields[0].label !== item.label || item.fields[0].optional
  const [values, setValues] = useState<Readonly<Record<string, string>>>({})
  const [submitting, setSubmitting] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [fileRefused, setFileRefused] = useState(false)
  /** The fields the chat filled in, by name, until the person changes one. */
  const [filledIn, setFilledIn] = useState<readonly string[]>([])
  /** Saved secrets that a field has the name of, and the ones the person chose. By field. */
  const [offered, setOffered] = useState<ReadonlyMap<string, SavedSecret>>(new Map())
  const [chosen, setChosen] = useState<ReadonlyMap<string, SavedSecret>>(new Map())
  // New fields for each try: hidden again, and with nothing to undo.
  const [round, setRound] = useState(0)
  // Enter and click can both submit before a render.
  const inFlight = useRef(false)
  const triedBefore = useRef(false)
  const alive = useRef(false)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])

  const { sessionId } = props.view
  const [asker, setAsker] = useState('The agent')
  const title = item.forFailedCall ? 'A command says that it lacks a secret' : `${asker} asks for a secret`
  useEffect(() => {
    let live = true
    void askingHarness(iii, sessionId).then((next) => {
      if (live && next !== null) setAsker(next)
    })
    return () => {
      live = false
    }
  }, [iii, sessionId])

  const inputId = (index: number) => `${formId}-${index}`
  const answer = secretRequestAnswerInput(item, values, chosen)
  const tooLong = inputs.find(
    (input) => new TextEncoder().encode(secretRequestValue(values, input.key)).length > MAX_VALUE_BYTES,
  )
  const alert =
    blocked !== null && blocked !== 'loading'
      ? BLOCKED_TEXT[blocked]
      : tooLong
        ? `${tooLong.label} is over 64 KB, so it can't be saved.`
        : error
  const describedBy = [askerId, reasonId, commandId, goesToId, ...(alert === null ? [] : [errorId])].join(' ')
  const canSave = connected && blocked === null && answer !== null && !tooLong

  const change = (next: Readonly<Record<string, string>>, picked = chosen, filled: readonly string[] = []) => {
    setError(null)
    setFileRefused(false)
    setFilledIn(filled)
    setValues(next)
    setChosen(picked)
    // "What you typed" is only what the person typed here.
    const typed = Object.entries(next).some(([name, value]) => value !== '' && !filled.includes(name))
    // Not after a try whose reply was lost: that one may still have counted.
    if (!triedBefore.current) props.onLost(wasLost(typed, picked.size > 0))
  }

  const isEmpty = (input: SecretRequestInput) => !chosen.has(input.key) && !secretRequestValue(values, input.key).trim()
  const formRef = useRef<HTMLFormElement>(null)
  const focusInput = (index: number) => formRef.current?.ownerDocument.getElementById(inputId(index))?.focus()
  const fill = (index: number, value: string) => {
    const input = inputs[index]
    if (inFlight.current || blocked !== null || !input || chosen.has(input.key)) return false
    flushSync(() => change({ ...values, [input.key]: value }))
    focusInput(index)
    return true
  }
  // A key the person kept out of the message goes in by itself. Saving it for
  // the command on the card stays theirs.
  const hidden = inputs.filter((input) => input.secret)
  const names = hidden.map((input) => input.key)
  /** What the chat gave before: a field the person changed or emptied since stays as it is. */
  const given = useRef(new Map<string, string>())
  const askChat = useEffectEvent(() =>
    tellChat(formRef.current, {
      sessionId,
      names,
      state: 'open',
      fill: (kept) => {
        const fills = names.filter((name) => {
          const value = secretRequestValue(kept, name)
          const before = given.current.get(name)
          const now = secretRequestValue(values, name)
          return value !== '' && value !== before && !chosen.has(name) && (now === '' || now === before)
        })
        if (fills.length === 0 || inFlight.current) return
        for (const name of fills) given.current.set(name, secretRequestValue(kept, name))
        const next = { ...values, ...Object.fromEntries(fills.map((name) => [name, secretRequestValue(kept, name)])) }
        change(next, chosen, [...new Set([...filledIn, ...fills])])
      },
    }),
  )
  // On a card for a command that failed, a program's output chose the names. It
  // must not choose which of the person's keys stands ready for it.
  const takesValues = blocked === null && !item.forFailedCall
  const wanted = names.join()
  /** Counts the reads: after a save that failed, one of them may be gone. */
  const [reads, setReads] = useState(0)
  useEffect(() => {
    if (!takesValues || wanted === '') return
    let live = true
    void savedSecrets(iii, wanted.split(',')).then((next) => {
      // No answer says nothing about what is there.
      if (live && next !== null) setOffered(next)
    })
    return () => {
      live = false
    }
  }, [takesValues, iii, wanted, reads])
  /** Two presses, never one: this only puts the name into the field. */
  const choose = (index: number, saved: SavedSecret | null) => {
    const { key } = inputs[index]
    if (inFlight.current) return
    const next = new Map(chosen)
    if (saved === null) next.delete(key)
    else next.set(key, saved)
    flushSync(() => change({ ...values, [key]: '' }, next, filledIn))
    focusInput(index)
  }
  useEffect(() => {
    if (!takesValues) return
    askChat()
    return onKeptKeys(formRef.current, () => askChat())
  }, [takesValues])
  useSecretRequestPasteTarget(formRef, (value) =>
    fill(
      inputs.findIndex(
        (input) => input.secret && !chosen.has(input.key) && !secretRequestValue(values, input.key).trim(),
      ),
      value,
    ),
  )
  useImperativeHandle(props.files, () => ({
    refuse: () => setFileRefused(true),
    fill: (text) => {
      const active = formRef.current?.ownerDocument.activeElement as HTMLInputElement | HTMLTextAreaElement | null
      const at = inputs.findIndex((_, index) => inputId(index) === active?.id)
      const index = at < 0 ? inputs.findIndex(isEmpty) : at
      const held = index < 0 ? '' : secretRequestValue(values, inputs[index].key)
      // Where the caret stands, unless the field shows something else than it holds.
      const whole = at < 0 || active?.value !== held
      const start = whole ? 0 : (active.selectionStart ?? held.length)
      const end = whole ? held.length : (active.selectionEnd ?? held.length)
      return fill(index, held.slice(0, start) + text + held.slice(end))
    },
  }))

  /** Runs one try with the fields empty, and puts the text back unless it is `done`. */
  const attempt = async (doing: string, run: () => Promise<{ done: true } | { done: false; text: string }>) => {
    if (inFlight.current) return
    if (until !== undefined && Date.now() >= until) return props.onOver('expired')
    inFlight.current = true
    // A password field that leaves the page with text in it can prompt to save a login,
    // so the card is emptied before it closes; a failed answer puts the values back.
    const typed = values
    const filled = filledIn
    setFileRefused(false)
    setFilledIn([])
    // The field goes with its text. The caret stays in the card meanwhile: what
    // the person types on must not reach the message box.
    const form = formRef.current
    if (form?.contains(form.ownerDocument.activeElement)) form.focus()
    setSubmitting(doing)
    setError(null)
    setValues({})
    setRound((current) => current + 1)
    const result = await run()
    inFlight.current = false
    if (!alive.current) return
    if (result.done) return setSubmitting('')
    const active = formRef.current?.ownerDocument.activeElement
    flushSync(() => {
      setSubmitting('')
      setValues(typed)
      setFilledIn(filled)
      setError(result.text)
    })
    // The caret comes back too, unless the person went on elsewhere meanwhile.
    if (active == null || active === active.ownerDocument.body || formRef.current?.contains(active)) focusInput(0)
  }

  const onSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!canSave || answer === null || target === null) return
    void attempt('Saving…', async () => {
      const lost = wasLost(
        answer.some((each) => 'value' in each && !filledIn.includes(each.name)),
        chosen.size > 0,
      )
      // From here on it may have arrived, whatever this page hears of it.
      props.onLost('')
      const result = await saveForOnce(iii, target, answer, {
        open: () => alive.current,
        unsure: () => setSubmitting('Not sure it arrived. Asking the secrets worker…'),
        triedBefore: triedBefore.current,
        lost,
      })
      if (result.kind !== 'saved') {
        if (result.unsure) triedBefore.current = true
        if (!triedBefore.current) props.onLost(lost)
      }
      switch (result.kind) {
        case 'saved':
          // Of the keys it kept, the chat forgets the ones that went from here.
          if (takesValues) {
            tellChat(formRef.current, { sessionId, names: names.filter((name) => !chosen.has(name)), state: 'saved' })
          }
          props.onSaved(result.note)
          return { done: true }
        case 'over':
          props.onOver(result.state)
          return { done: true }
        case 'left':
          return { done: true }
        case 'failed':
          setReads((count) => count + 1)
          props.onDoubt()
          return { done: false, text: result.text }
      }
    })
  }

  const decline = () =>
    void attempt(item.forFailedCall ? 'Closing…' : 'Telling the agent…', async () => {
      try {
        props.onDeclined(await answerSecretAsk(iii, props.view, false))
        return { done: true }
      } catch {
        props.onDoubt()
        return {
          done: false,
          text: `${item.forFailedCall ? "The card couldn't be closed." : "The agent couldn't be told."} Try again.`,
        }
      }
    })

  const busy = submitting !== ''
  const field = (input: SecretRequestInput, index: number) => {
    const saved = chosen.get(input.key)
    if (saved !== undefined) {
      return (
        <SecretRequestSaved
          key={input.key}
          id={inputId(index)}
          input={input}
          label={multiple ? input.label : undefined}
          saved={saved}
          disabled={busy}
          describedBy={describedBy}
          onType={() => choose(index, null)}
        />
      )
    }
    const offer = input.secret && isEmpty(input) ? offered.get(input.key) : undefined
    return (
      <SecretRequestField
        key={`${round}:${input.key}`}
        offer={offer}
        onChoose={() => offer && choose(index, offer)}
        id={inputId(index)}
        input={input}
        label={multiple ? input.label : undefined}
        value={secretRequestValue(values, input.key)}
        disabled={busy}
        invalid={error !== null}
        describedBy={describedBy}
        onChange={(value) => change({ ...values, [input.key]: value })}
      />
    )
  }

  return (
    <SecretRequestFrame
      ref={formRef}
      aria-label={title}
      aria-busy={busy || undefined}
      onSubmit={onSubmit}
      // On click, not pointerdown: the mousedown that follows a pointerdown
      // moves focus back off the input. A click that ends a text selection
      // leaves it alone so the reason can still be copied.
      onClick={(event) => {
        if (!(event.target instanceof Element) || !event.currentTarget.contains(event.target)) return
        if (event.target.closest('input, textarea, button, label, a, pre')) return
        const ownerDocument = event.currentTarget.ownerDocument
        if (ownerDocument.defaultView?.getSelection()?.isCollapsed === false) return
        const empty = inputs.findIndex(isEmpty)
        focusInput(Math.max(empty, 0))
      }}
    >
      <SecretRequestHeader id={askerId} title={title}>
        {until === undefined ? null : <TimeLeft until={until} onOver={() => props.onOver('expired')} />}
      </SecretRequestHeader>
      <SecretRequestBody>
        <SecretRequestReason
          id={reasonId}
          item={item}
          // Not for a chosen one: a click on the words would press its button.
          labelFor={multiple || blocked !== null || chosen.size > 0 ? undefined : inputId(0)}
        />
        <CommandBlock id={commandId} command={target?.command} />
        {/* The hour is `ONCE_SECONDS`. Both halves stand for every command: none is known to be safe. */}
        <p id={goesToId} className="harness-ui-secret-terms">
          Goes to this command, once, within the next hour. The agent isn't shown it. But it can change what this
          command runs, and this command, or another one it runs meanwhile, can show it the value.
        </p>
        {blocked === null ? <div className="harness-ui-secret-inputs">{inputs.map(field)}</div> : null}
        {filledIn.length === 0 ? null : (
          <p role="status" className="harness-ui-secret-note">
            {multiple
              ? `${hidden.flatMap(({ key, label }) => (filledIn.includes(key) ? [label] : [])).join(', ')}: filled`
              : 'Filled'}{' '}
            in with what you kept out of this chat. Only Save hands it over.
          </p>
        )}
        {alert === null ? null : <SecretRequestAlert id={errorId}>{alert}</SecretRequestAlert>}
        {fileRefused ? <SecretRequestAlert id={fileId}>{noFile(blocked === null && !busy)}</SecretRequestAlert> : null}
        {chosen.size === 0 || blocked !== null ? null : (
          <p id={handsId} role="status" className="harness-ui-secret-hands">
            This hands your saved{' '}
            {[...chosen.values()].map(({ name }, index) => (
              <Fragment key={name}>
                {index === 0 ? '' : index === chosen.size - 1 ? ' and ' : ', '}
                <code>{name}</code>
              </Fragment>
            ))}{' '}
            to the command above, once.
          </p>
        )}
        <div className="harness-ui-secret-foot">
          <p role="status" className="harness-ui-secret-note">
            {submitting || (connected ? '' : 'Not connected. You can save once it is again.')}
          </p>
          {/* One group, so a narrow pane wraps the buttons together. */}
          <div className="harness-ui-secret-buttons">
            <Button type="button" size="sm" variant="ghost" disabled={busy || !connected} onClick={decline}>
              Not now
            </Button>
            {blocked === 'loading' ? null : blocked !== null ? (
              <Button type="button" size="sm" variant="secondary" disabled={!connected} onClick={props.onRetry}>
                Try again
              </Button>
            ) : (
              <Button
                type="submit"
                size="sm"
                variant="primary"
                disabled={busy || !canSave}
                aria-describedby={chosen.size === 0 ? undefined : handsId}
              >
                Save
              </Button>
            )}
          </div>
        </div>
      </SecretRequestBody>
    </SecretRequestFrame>
  )
}

/** What the person says yes to: all of it shows, whatever is in it. Each word
 *  stands on its own, so that none turns the order of the others around. */
function CommandBlock({ id, command }: { id: string; command: SecretCommand | undefined }) {
  if (command === undefined) {
    return (
      <div id={id} className="harness-ui-secret-command">
        <p role="status" className="harness-ui-secret-note">
          Loading the command…
        </p>
      </div>
    )
  }
  const size = commandSize(command)
  const unusual = unusualWords(command)
  return (
    <div id={id} className="harness-ui-secret-command">
      {size === null ? null : <p className="harness-ui-secret-note">{size}</p>}
      <pre>
        <code>
          {commandWords(command).map((word, index) => (
            <Fragment key={`${index}:${word}`}>
              {index === 0 ? '' : ' '}
              <bdi>{word}</bdi>
            </Fragment>
          ))}
        </code>
      </pre>
      <p className="harness-ui-secret-note">
        in{' '}
        <code>
          <bdi>{quoted(command.cwd)}</bdi>
        </code>
      </p>
      {unusual.length === 0 ? null : (
        <p className="harness-ui-secret-unusual">
          Unusual characters in:{' '}
          {unusual.map((word, index) => (
            <Fragment key={word}>
              {index === 0 ? '' : ', '}
              <bdi>{word}</bdi>
            </Fragment>
          ))}
        </p>
      )}
    </div>
  )
}
