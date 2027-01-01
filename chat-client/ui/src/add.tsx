/** The "+" of the field: a question to press, files, and what the person's other workers have. */

import { Popover, PopoverContent, PopoverTrigger, uiClasses } from '@iii-dev/console-ui'
import { Camera, ChevronLeft, ChevronRight, Folder, Image, LoaderCircle, Paperclip, Plus } from '@iii-workers/icons'
import { type KeyboardEvent, type RefObject, useEffect, useId, useRef, useState } from 'react'
import type { ThingItem, ThingKind } from './api'
import { MOST_THINGS } from './drafts'
import { Figure } from './figure'
import { useSheet } from './menu'
import { useChat } from './model'
import { say } from './say'
import { useScreen } from './screen'
import { sizeOf } from './size'
import { KindTile } from './things'

/** What is looked for, said by its kind. */
const LOOKS_FOR: Record<ThingKind['kind'], string> = {
  ticket: 'Search tickets',
  pull: 'Search, or paste an address',
  file: 'Search files',
  rows: 'Search tables and queries',
}

export interface AddProps {
  /** Null where there is one already: a message asks one question. */
  onAsk: ((words: string) => void) | null
  onFiles: (files: readonly File[]) => void
  /** Takes what was chosen into the message. Done once it is there; else it says why not. */
  onThing: (kind: ThingKind['kind'], item: ThingItem) => Promise<void>
  /** How many go along already. */
  taken: number
  /** Where the keyboard goes on once it is closed. */
  back: RefObject<HTMLElement | null>
}

export function AddMenu({ onAsk, onFiles, onThing, taken, back }: AddProps) {
  const { model, status } = useScreen()
  const [open, setOpen] = useState(false)
  const [kind, setKind] = useState<ThingKind | null>(null)
  const kinds = useChat(model, (s) => s.kinds)
  const sheet = useSheet()
  const files = useRef<HTMLInputElement>(null)
  const first = useRef<HTMLInputElement>(null)
  const sheetTitle = useRef<HTMLHeadingElement>(null)
  const change = (next: boolean) => {
    setOpen(next)
    if (!next) return
    setKind(null)
    // A bucket or a connection may have come since.
    void model.readKinds()
  }
  const done = () => setOpen(false)
  /** The same field for all three: what is asked of it is set right before it opens. */
  const pick = (accept: string, camera = false) => {
    const input = files.current
    if (!input) return
    input.accept = accept
    if (camera) input.setAttribute('capture', 'environment')
    else input.removeAttribute('capture')
    input.click()
    done()
  }
  const there = status.can.things && kinds.some((k) => k.ready) ? kinds : []
  const most = `Up to ${sizeOf(status.max_file_bytes)} each`
  return (
    <>
      <input
        aria-hidden
        hidden
        multiple
        onChange={(e) => {
          onFiles([...(e.target.files ?? [])])
          e.target.value = ''
        }}
        ref={files}
        tabIndex={-1}
        type="file"
      />
      <Popover onOpenChange={change} open={open}>
        <PopoverTrigger
          render={
            <button
              aria-label="Add to the message"
              className="tc-tool tc-tool--add"
              title="Add to the message"
              type="button"
            >
              <Plus size={18} />
            </button>
          }
        />
        <PopoverContent
          align="start"
          aria-label={kind ? kind.name : 'Add to the message'}
          className={['tc-menu tc-more', sheet].filter(Boolean).join(' ')}
          finalFocus={back}
          // On a phone the keyboard would cover what there is to choose.
          initialFocus={sheet ? sheetTitle : onAsk ? first : true}
          alignOffset={sheet ? 0 : -2}
          side="top"
          sideOffset={8}
        >
          {kind ? (
            <Find kind={kind} onBack={() => setKind(null)} onDone={done} onThing={onThing} />
          ) : (
            <>
              {sheet ? (
                <h2 className="tc-more__title" ref={sheetTitle} tabIndex={-1}>
                  Add to the message
                </h2>
              ) : null}
              {onAsk ? (
                <AskRow
                  field={first}
                  onAsk={(words) => {
                    onAsk(words)
                    done()
                  }}
                />
              ) : null}
              {sheet ? (
                <div className="tc-more__ways">
                  <button onClick={() => pick('image/*,video/*')} type="button">
                    <Image size={24} /> Photos
                  </button>
                  <button onClick={() => pick('image/*', true)} type="button">
                    <Camera size={24} /> Camera
                  </button>
                  <button onClick={() => pick('')} type="button">
                    <Folder size={24} /> Files
                  </button>
                </div>
              ) : (
                <button className="tc-more__row" onClick={() => pick('')} type="button">
                  <Paperclip size={18} />
                  <b>Files from this computer</b>
                </button>
              )}
              {there.length > 0 ? <Kinds kinds={there} onKind={setKind} taken={taken} /> : null}
              <p className="tc-more__note">{most}</p>
            </>
          )}
        </PopoverContent>
      </Popover>
    </>
  )
}

function AskRow({ field, onAsk }: { field: RefObject<HTMLInputElement | null>; onAsk: (words: string) => void }) {
  const [words, setWords] = useState('')
  return (
    <div className="tc-more__ask">
      <Figure tall={14} />
      <span className="tc-more__words">
        <input
          aria-label="Ask for something to press"
          enterKeyHint="done"
          onChange={(e) => setWords(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || e.nativeEvent.isComposing) return
            e.preventDefault()
            onAsk(words)
          }}
          placeholder="Thursday, Friday or Monday?"
          ref={field}
          value={words}
        />
      </span>
      <button onClick={() => onAsk(words)} type="button">
        Make it
      </button>
    </div>
  )
}

function Kinds({
  kinds,
  taken,
  onKind,
}: {
  kinds: readonly ThingKind[]
  taken: number
  onKind: (kind: ThingKind) => void
}) {
  const id = useId()
  const full = taken >= MOST_THINGS
  return (
    <>
      <p className={`tc-choices__name ${uiClasses.eyebrow}`} id={id}>
        From your workers
      </p>
      <fieldset aria-labelledby={id} className="tc-more__kinds">
        {kinds.map((kind) => (
          <button
            // It says why it can not be pressed, so it can be reached.
            aria-disabled={!kind.ready || (full && kind.kind !== 'file') || undefined}
            className="tc-more__row"
            key={kind.kind}
            onClick={() => kind.ready && (!full || kind.kind === 'file') && onKind(kind)}
            type="button"
          >
            <KindTile dark kind={kind.kind} />
            <span>
              <b>{kind.name}</b>
              <span>{kind.ready ? kind.worker : kind.why}</span>
            </span>
          </button>
        ))}
      </fieldset>
      {full ? <p className="tc-more__note">{MOST_THINGS} go along already, which is the most.</p> : null}
    </>
  )
}

interface Place {
  id: string
  title: string
}

/** One of a kind, looked for where the kinds stood. A folder, a repository or a connection opens in the same place. */
function Find({
  kind,
  onBack,
  onDone,
  onThing,
}: {
  kind: ThingKind
  onBack: () => void
  onDone: () => void
  onThing: AddProps['onThing']
}) {
  const { model } = useScreen()
  const [text, setText] = useState('')
  const [places, setPlaces] = useState<readonly Place[]>([])
  const [found, setFound] = useState<{ items: ThingItem[]; more: boolean } | null>(null)
  const [error, setError] = useState<string | null>(null)
  /** The one that is on its way into the message. */
  const [taking, setTaking] = useState<string | null>(null)
  const field = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const inside = places.at(-1)
  const insideId = inside?.id

  useEffect(() => field.current?.focus(), [])
  useEffect(() => {
    let here = true
    const ask = { kind: kind.kind, text: text.trim(), ...(insideId ? { inside: insideId } : {}) }
    // While it is typed, the last word is what is asked for.
    const timer = setTimeout(
      () => {
        model.call<{ items: ThingItem[]; more: boolean }>('thing::search', ask).then(
          (answer) => {
            if (!here) return
            setFound(answer)
            setError(null)
          },
          (e) => here && setError(say(e)),
        )
      },
      ask.text ? 220 : 0,
    )
    return () => {
      here = false
      clearTimeout(timer)
    }
  }, [model, kind.kind, text, insideId])

  const go = (next: readonly Place[]) => {
    setPlaces(next)
    setText('')
    setFound(null)
    setError(null)
    field.current?.focus()
  }
  const back = () => (places.length > 0 ? go(places.slice(0, -1)) : onBack())
  const take = async (item: ThingItem) => {
    if (taking) return
    if (item.opens) return go([...places, { id: item.id, title: item.title }])
    setTaking(item.id)
    setError(null)
    try {
      await onThing(kind.kind, item)
      onDone()
    } catch (e) {
      setError(say(e))
      setTaking(null)
    }
  }
  /** Up and down through what was found, from the field and back to it. */
  const move = (e: KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    const rows = [...(list.current?.querySelectorAll<HTMLElement>('button') ?? [])]
    const at = rows.indexOf(document.activeElement as HTMLElement) + (e.key === 'ArrowDown' ? 1 : -1)
    e.preventDefault()
    if (at < 0) field.current?.focus()
    else rows[Math.min(at, rows.length - 1)]?.focus()
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the keys go through the field and the list in it
    <div className="tc-find" onKeyDown={move}>
      <div className="tc-find__top">
        <button aria-label={inside ? 'Back to where it is' : 'Back'} className="tc-tool" onClick={back} type="button">
          <ChevronLeft size={18} />
        </button>
        <input
          aria-label={LOOKS_FOR[kind.kind]}
          autoComplete="off"
          enterKeyHint="search"
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Backspace' && !text) {
              e.preventDefault()
              back()
            } else if (e.key === 'Enter' && !e.nativeEvent.isComposing && found?.items[0]) {
              e.preventDefault()
              void take(found.items[0])
            }
          }}
          placeholder={inside ? `Search in ${inside.title}` : LOOKS_FOR[kind.kind]}
          ref={field}
          value={text}
        />
        <KindTile dark kind={kind.kind} />
      </div>
      <div className="tc-find__list" ref={list}>
        {found?.items.map((item) => (
          <button
            aria-busy={taking === item.id || undefined}
            className="tc-more__row"
            key={item.id}
            onClick={() => void take(item)}
            type="button"
          >
            <span>
              <b dir="auto">{item.title}</b>
              {item.text ? <span>{item.text}</span> : null}
            </span>
            {item.hint ? <span className="tc-thing__key">{item.hint}</span> : null}
            {taking === item.id ? (
              <LoaderCircle className={uiClasses.spin} size={16} />
            ) : item.opens ? (
              <ChevronRight size={16} />
            ) : null}
          </button>
        ))}
      </div>
      <p className="tc-more__note" data-wrong={error ? '' : undefined} role="status">
        {error ??
          (!found
            ? `Asking ${kind.worker}…`
            : found.items.length === 0
              ? text.trim()
                ? `Nothing in ${inside?.title ?? kind.worker} for “${text.trim()}”`
                : `Nothing in ${inside?.title ?? kind.worker} yet`
              : found.more
                ? 'There is more: write some of its name'
                : null)}
      </p>
    </div>
  )
}
