import { Check, ChevronDown, ChevronUp, ExternalLink, Laptop, MessageSquare } from '@iii-workers/icons'
import { type ReactNode, useEffect, useId, useRef, useState } from 'react'
import {
  CHANGE_TESTED,
  checkedWords,
  FIX_TESTED,
  type Fix,
  type FixChange,
  type FixFile,
  fixTitle,
  mainOf,
  ON_MESSAGE,
  type Tested,
  testedOf,
} from './fix-ready'

/** The two signals around the machine: what it checked above, whether the fix was tested below. */
function FixTile({ fix }: { fix: Fix }) {
  return (
    <span className="cp-fx-tile" aria-hidden="true">
      {/* lint-allow no-inline-svg: the two signals drawn as a ring, not an icon */}
      <svg viewBox="0 0 32 32" fill="none" aria-hidden="true">
        <path data-is="seen" d="M1.5 11V9.5a8 8 0 0 1 8-8h13a8 8 0 0 1 8 8V20" />
        <path data-is={testedOf(mainOf(fix))} d="M30.5 23.5a8 8 0 0 1-8 7h-13a8 8 0 0 1-8-8V14" />
      </svg>
      <Laptop size={16} />
    </span>
  )
}

/** Its agent is on what the person wrote. */
function OnMessageTile() {
  return (
    <span className="cp-fx-tile" data-is="message" aria-hidden="true">
      <MessageSquare size={16} />
    </span>
  )
}

function Sign({ is }: { is: Tested }) {
  return (
    <i className="cp-fx-sign" data-is={is} aria-hidden="true">
      {is === 'seen' ? (
        <Check size={16} />
      ) : is === 'said' ? (
        <MessageSquare size={16} />
      ) : (
        // lint-allow no-inline-svg: an empty box drawn dashed, not an icon
        <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="1" y="1" width="14" height="14" rx="4.5" />
        </svg>
      )}
      {is === 'unknown' && '?'}
    </i>
  )
}

const lines = ({ added, removed, is }: FixFile) =>
  [added != null && `+${added}`, removed != null && `−${removed}`, is].filter(Boolean).join(' ')

function Files({ files }: { files: readonly FixFile[] }) {
  return files.map((f) => (
    <span className="cp-fx-file" key={f.file}>
      {f.file} {lines(f)}
    </span>
  ))
}

const many = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

/** What the person's message did to a change, or that it did nothing. */
function Seal({ is, children }: { is: 'new' | 'same'; children: string }) {
  return (
    <span className="cp-fx-seal" data-is={is}>
      <MessageSquare size={16} aria-hidden="true" />
      {children}
    </span>
  )
}

/**
 * The changes of a fix: the first one, whole, and the others under it, which open right here. While its agent is on a
 * message they are what was ready, and none is said before it is opened.
 */
function FixCard({ fix, changes }: { fix: Fix; changes: readonly FixChange[] }) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const pressed = useRef(false)
  const button = useRef<HTMLButtonElement>(null)
  // Its button changes place with the card: the focus goes with it.
  useEffect(() => {
    if (pressed.current) button.current?.focus({ preventScroll: true })
  }, [open])
  const [first, ...rest] = changes
  const files = fix.more_files ?? 0
  const see = fix.pull_url ? (
    <a className="cp-fx-see" href={`${fix.pull_url}/files`} target="_blank" rel="noreferrer">
      See what changed
      <ExternalLink size={16} aria-hidden="true" />
    </a>
  ) : null
  const was = !!fix.on_message
  const out = was ? [] : (fix.taken_out ?? [])
  const more = rest.length + files + out.length > 0
  const seal = was ? null : fix.after_message === 'changed' ? (
    <Seal is="new">Changed after your message</Seal>
  ) : fix.after_message === 'same' ? (
    <Seal is="same">Same as before your message</Seal>
  ) : null
  const toggle = (words: string) => (
    <button
      ref={button}
      type="button"
      className="cp-fx-more"
      aria-expanded={open}
      aria-controls={id}
      onClick={() => {
        pressed.current = true
        setOpen(!open)
      }}
    >
      {words}
      {open ? <ChevronUp size={16} aria-hidden="true" /> : <ChevronDown size={16} aria-hidden="true" />}
    </button>
  )
  if (was && !changes.length) return null
  if (was && !open)
    return (
      <div className={`cp-fx-card ${more ? 'has-more' : ''}`} id={id}>
        <div className="cp-fx-main cp-fx-was">
          What was ready
          {toggle(many(changes.length, 'change'))}
        </div>
      </div>
    )
  if (!open)
    return (
      <div className={`cp-fx-card ${more ? 'has-more' : ''}`} id={id}>
        <div className={`cp-fx-main ${seal ? 'has-seal' : ''}`}>
          {seal}
          {first?.what && <b>{first.what}</b>}
          <span className="cp-fx-foot">
            <span className="cp-fx-files">
              <Files files={first?.files.slice(0, 1) ?? []} />
              {(first?.files.length ?? 0) > 1 && (
                <span className="cp-fx-file">and {many((first?.files.length ?? 0) - 1, 'more file')}</span>
              )}
            </span>
            {more
              ? toggle(
                  rest.length
                    ? many(rest.length, 'more change')
                    : files
                      ? many(files, 'more file')
                      : `${out.length} taken out`,
                )
              : see}
          </span>
        </div>
      </div>
    )
  return (
    <div className="cp-fx-card" id={id}>
      <ul>
        {changes.map((c, i) => (
          <li key={`${i} ${c.what}`}>
            <span className="cp-fx-what">
              {!was && c.after_message && <Seal is="new">Changed after your message</Seal>}
              {c.what ? (
                <b>{c.what}</b>
              ) : (
                <span>{c.yours ? 'Your own changes' : 'Also changes, with no word of the agent'}</span>
              )}
              <Files files={c.files} />
            </span>
            {!c.yours && (
              <span className="cp-fx-tested">
                <Sign is={testedOf(c)} />
                {CHANGE_TESTED[testedOf(c)]}
              </span>
            )}
          </li>
        ))}
        {files > 0 && <li className="cp-ui-faint">{many(files, 'more file')}</li>}
        {out.map((c, i) => (
          <li key={`out ${i} ${c.what}`}>
            <span className="cp-fx-what">
              <Seal is="new">Taken out after your message</Seal>
              {c.what && <s>{c.what}</s>}
              <Files files={c.files} />
            </span>
          </li>
        ))}
      </ul>
      <div className="cp-fx-end">
        {see}
        {toggle('Fold')}
      </div>
    </div>
  )
}

/** A ready fix in Needs you: what is known of it, what it changes, and its button. None while its agent is on a message. */
export function FixRow({
  fix,
  project,
  machine,
  onOpen,
  deploy,
  aside,
}: {
  fix: Fix
  project: string | null
  machine: string | null | undefined
  onOpen: (() => void) | null
  deploy: ReactNode
  aside?: ReactNode
}) {
  const tested = testedOf(mainOf(fix))
  const title = (
    <>
      <b>{fix.on_message ? ON_MESSAGE : fixTitle(fix)}</b> {project && <span className="cp-ui-faint">{project}</span>}
    </>
  )
  return (
    <div className="cp-fx">
      <div className="cp-fx-in">
        <div className="cp-fx-head">
          {fix.on_message ? <OnMessageTile /> : <FixTile fix={fix} />}
          <div className="cp-fx-text">
            {onOpen ? (
              <button type="button" className="cp-fx-t" onClick={onOpen}>
                {title}
              </button>
            ) : (
              <span className="cp-fx-t">{title}</span>
            )}
            {!fix.on_message && (
              <span className="cp-fx-signs">
                <span>
                  <Sign is="seen" />
                  {checkedWords(machine)}
                </span>
                <span>
                  <Sign is={tested} />
                  {FIX_TESTED[tested]}
                </span>
              </span>
            )}
          </div>
          {aside}
        </div>
        <FixCard fix={fix} changes={fix.changes ?? []} />
        {deploy}
      </div>
    </div>
  )
}
