// A fix that is ready, as Needs you shows it (control-plane/ui/src/fix-ready-view.tsx): what is known of it, whether what
// broke was tested, and what it changes, in its agent's words, the main change whole and the others one press away.
import { Check, ChevronDown, ChevronUp, ExternalLink, Laptop, MessageSquare } from '@iii-workers/icons'
import { useEffect, useId, useRef, useState } from 'react'
import type { FixChange, FixFile, FixStatus } from './fixLine'
import { NewTabHint } from './parts'

type Tested = 'seen' | 'said' | 'no' | 'unknown'
/** What this version doesn't know of a test is not known. */
const testedOf = (change: Pick<FixChange, 'tested'> | undefined): Tested =>
  change?.tested === 'seen' || change?.tested === 'said' || change?.tested === 'no' ? change.tested : 'unknown'

/** The change that says whether the fix itself was tested: the first one, unless another is marked. */
const mainOf = (fix: Pick<FixStatus, 'changes'>): FixChange | undefined =>
  fix.changes?.find((c) => c.main) ?? fix.changes?.[0]

/** Of the main change: whether what broke was tested, apart from the app building and starting. */
const FIX_TESTED: Record<Tested, string> = {
  seen: 'The fix itself was tested',
  said: 'Its agent says it tested the fix',
  no: "The fix itself wasn't tested",
  unknown: 'Not known if the fix was tested',
}
/** Of one change of the list. */
const CHANGE_TESTED: Record<Tested, string> = {
  seen: 'Tested',
  said: 'Its agent says it tested this',
  no: 'Not tested',
  unknown: 'Not known if it was tested',
}

/** What the item says and the band doesn't: why the last try was refused, a cause that wasn't found, commits left out. */
export function fixNote(description: string | null): string | null {
  if (!description) return null
  if (/Checked on this machine\. Deploy it to /.test(description))
    return /Leaves out your .*$/s.exec(description)?.[0] ?? null
  return /Checked, but the cause wasn't found\..*$/s.exec(description)?.[0] ?? description
}

/** The two signals around the machine: what it checked above, whether the fix was tested below. */
export function FixTile({ fix }: { fix: FixStatus }) {
  return (
    <span className="iii-cloud-fx-tile" aria-hidden="true">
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
export function OnMessageTile() {
  return (
    <span className="iii-cloud-fx-tile" data-is="message" aria-hidden="true">
      <MessageSquare size={16} />
    </span>
  )
}

function Sign({ is }: { is: Tested }) {
  return (
    <i className="iii-cloud-fx-sign" data-is={is} aria-hidden="true">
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
    <span className="iii-cloud-fx-file" key={f.file}>
      {f.file} {lines(f)}
    </span>
  ))
}

const many = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

/** What the person's message did to a change, or that it did nothing. */
function Seal({ is, children }: { is: 'new' | 'same'; children: string }) {
  return (
    <span className="iii-cloud-fx-seal" data-is={is}>
      <MessageSquare size={16} aria-hidden="true" />
      {children}
    </span>
  )
}

/**
 * The changes of a fix: the first one, whole, and the others under it, which open right here. While its agent is on a
 * message they are what was ready, and none is said before it is opened.
 */
export function FixCard({ fix, changes }: { fix: FixStatus; changes: readonly FixChange[] }) {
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
    <a className="iii-cloud-fx-see" href={`${fix.pull_url}/files`} target="_blank" rel="noreferrer">
      See what changed
      <ExternalLink size={16} aria-hidden="true" />
      <NewTabHint />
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
      className="iii-cloud-fx-more"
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
      <div className={`iii-cloud-fx-card ${more ? 'has-more' : ''}`} id={id}>
        <div className="iii-cloud-fx-main iii-cloud-fx-was">
          What was ready
          {toggle(many(changes.length, 'change'))}
        </div>
      </div>
    )
  if (!open)
    return (
      <div className={`iii-cloud-fx-card ${more ? 'has-more' : ''}`} id={id}>
        <div className={`iii-cloud-fx-main ${seal ? 'has-seal' : ''}`}>
          {seal}
          {first?.what && <b>{first.what}</b>}
          <span className="iii-cloud-fx-foot">
            <span className="iii-cloud-fx-files">
              <Files files={first?.files.slice(0, 1) ?? []} />
              {(first?.files.length ?? 0) > 1 && (
                <span className="iii-cloud-fx-file">and {many((first?.files.length ?? 0) - 1, 'more file')}</span>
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
    <div className="iii-cloud-fx-card" id={id}>
      <ul>
        {changes.map((c, i) => (
          <li key={`${i} ${c.what}`}>
            <span className="iii-cloud-fx-what">
              {!was && c.after_message && <Seal is="new">Changed after your message</Seal>}
              {c.what ? (
                <b>{c.what}</b>
              ) : (
                <span>{c.yours ? 'Your own changes' : 'Also changes, with no word of the agent'}</span>
              )}
              <Files files={c.files} />
            </span>
            {!c.yours && (
              <span className="iii-cloud-fx-tested" title={CHANGE_TESTED[testedOf(c)]}>
                <Sign is={testedOf(c)} />
                <span>{CHANGE_TESTED[testedOf(c)]}</span>
              </span>
            )}
          </li>
        ))}
        {files > 0 && <li className="iii-cloud-fx-file">{many(files, 'more file')}</li>}
        {out.map((c, i) => (
          <li key={`out ${i} ${c.what}`}>
            <span className="iii-cloud-fx-what">
              <Seal is="new">Taken out after your message</Seal>
              {c.what && <s>{c.what}</s>}
              <Files files={c.files} />
            </span>
          </li>
        ))}
      </ul>
      <div className="iii-cloud-fx-end">
        {see}
        {toggle('Fold')}
      </div>
    </div>
  )
}

/**
 * What is known of it: that the app runs here with it, which every ready fix did, and apart from that whether the fix
 * itself was tested.
 */
export function FixSigns({ fix, machine }: { fix: FixStatus; machine: string | null }) {
  const tested = testedOf(mainOf(fix))
  return (
    <span className="iii-cloud-fx-signs">
      <span>
        <Sign is="seen" />
        {`Builds and starts on ${machine || 'this machine'}`}
      </span>
      <span>
        <Sign is={tested} />
        {FIX_TESTED[tested]}
      </span>
    </span>
  )
}
