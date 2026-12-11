// The pieces every screen of Add a project shares (canvas Ov14 to Ov19): the page with its steps, the folder field
// with Browse, a row of a list with the state of its folder, and the tabs of step 1.

import type { Host } from '@iii-dev/console-ui'
import { Button, IconButton, Input, SegmentedControl, Skeleton } from '@iii-dev/console-ui'
import { ArrowLeft, ArrowUp, Check, Cloud, Folder, FolderGit2 } from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { useFolders } from './AddProject'
import { plainMessage, tilde } from './model'
import { BackLink, ListRow, Notice, Tile } from './parts'

export type AddStep = 1 | 2 | 3
const STEPS = ['Folder', 'Review', 'Check']

/** The steps' names: the last is "Open" for an environment already live (nothing to check before it). */
const stepsOf = (last?: string) => [STEPS[0], STEPS[1], last ?? STEPS[2]]

/** `Step 2 of 3 · Review`: what a phone's bar says where a desktop draws the three steps. */
export const stepLine = (step: AddStep, last?: string) => `Step ${step} of 3 · ${stepsOf(last)[step - 1]}`

/** The three steps, the one in progress filled and the ones done checked (Ov14). */
function Steps({ step, last }: { step: AddStep; last?: string }) {
  return (
    <ol className="iii-cloud-add-steps" aria-label={`Add a project, step ${step} of 3`}>
      {stepsOf(last).map((label, i) => {
        const n = (i + 1) as AddStep
        return (
          <li key={label} className="iii-cloud-add-step" data-state={n < step ? 'done' : n === step ? 'now' : 'next'}>
            <span className="iii-cloud-add-dot" aria-hidden>
              {n < step ? <Check /> : n}
            </span>
            <span aria-current={n === step ? 'step' : undefined}>{label}</span>
          </li>
        )
      })}
    </ol>
  )
}

/**
 * Every screen of the flow: the steps (a phone's bar says the step instead), the way back, the title with its
 * lead, the body, and `foot`, the bar that stays at the bottom with the one action.
 */
export function AddPage({
  step,
  narrow,
  back,
  title,
  lead,
  center,
  children,
  foot,
  last,
}: {
  step: AddStep
  narrow: boolean
  /** Where Back goes (a name and an action); none on the first run's first screen. */
  back?: { label: string; onClick: () => void }
  title: ReactNode
  lead?: ReactNode
  /** The centred column of the GitHub screen. */
  center?: boolean
  children: ReactNode
  foot?: ReactNode
  /** The third step's name, when it is not Check. */
  last?: string
}) {
  return (
    <div className="iii-cloud-add iii-cloud-place" data-narrow={narrow ? '' : undefined}>
      {narrow ? (
        <div className="iii-cloud-add-bar">
          {back ? (
            <IconButton label={back.label} variant="ghost" onClick={back.onClick}>
              <ArrowLeft />
            </IconButton>
          ) : null}
          <span className="iii-cloud-add-bartext">
            <span className="iii-cloud-add-bartitle">Add a project</span>
            <span className="iii-cloud-desc">{stepLine(step, last)}</span>
          </span>
        </div>
      ) : (
        <Steps step={step} last={last} />
      )}
      <div className="iii-cloud-add-col" data-center={center ? '' : undefined} data-step={step}>
        {!narrow && back ? <BackLink onClick={back.onClick}>{back.label}</BackLink> : null}
        <div className="iii-cloud-add-head">
          <h1 className="iii-cloud-start-title">{title}</h1>
          {lead ? <p className="iii-cloud-add-lead">{lead}</p> : null}
        </div>
        {children}
        {foot}
      </div>
    </div>
  )
}

export type AddTab = 'folder' | 'cloud'

/** Where the project is (step 1): a folder of this machine, or a project iii cloud has. */
export function AddTabs({ value, onChange }: { value: AddTab; onChange: (t: AddTab) => void }) {
  return (
    <SegmentedControl<AddTab>
      aria-label="Where the project is"
      className="iii-cloud-track"
      value={value}
      onChange={onChange}
      options={[
        { value: 'folder', label: 'A folder on this machine', icon: <Folder /> },
        { value: 'cloud', label: 'A project in iii cloud', icon: <Cloud /> },
      ]}
    />
  )
}

/** The folders under a path, to walk with Up and the names; "Choose this folder" takes the one on screen. */
function FolderBrowser({
  host,
  from,
  onChoose,
  onUse,
}: {
  host: Host
  from: string
  onChoose: (path: string) => void
  /** A git repository is the project itself: its row picks it directly instead of listing inside it. */
  onUse?: (path: string) => void
}) {
  const [at, setAt] = useState(from.trim() || null)
  const { data, error, loading } = useFolders(host, at)
  return (
    <section className="iii-cloud-add-browser" aria-label="Browse folders">
      <div className="iii-cloud-add-browserhead">
        <IconButton
          label="Up one folder"
          variant="ghost"
          disabled={!data?.parent}
          onClick={() => setAt(data?.parent ?? at)}
        >
          <ArrowUp />
        </IconButton>
        <span className="iii-cloud-mono iii-cloud-pathcut iii-cloud-add-browserpath">
          {data ? tilde(data.path) : (at ?? '')}
        </span>
        <Button size="sm" variant="secondary" disabled={!data} onClick={() => data && onChoose(data.path)}>
          Choose this folder
        </Button>
      </div>
      {error ? (
        <Notice
          variant="warn"
          headline={plainMessage(error)}
          action={
            <Button size="sm" variant="secondary" onClick={() => setAt('')}>
              Go to your home folder
            </Button>
          }
        />
      ) : loading && !data ? (
        <Skeleton className="iii-cloud-add-skel" />
      ) : data?.folders.length ? (
        <ul className="iii-cloud-add-browserlist">
          {data.folders.map((f) => (
            <li key={f.path}>
              <ListRow
                size="sm"
                lead={f.git ? <FolderGit2 aria-hidden /> : <Folder aria-hidden />}
                name={f.name}
                chevron
                onClick={() => (onUse && f.git && !f.worktree ? onUse(f.path) : setAt(f.path))}
              />
            </li>
          ))}
        </ul>
      ) : (
        <p className="iii-cloud-desc iii-cloud-add-browsernote">No folders in here.</p>
      )}
    </section>
  )
}

/**
 * A folder of this machine, typed (`onChange`; Enter sends it to `onEnter`) or browsed. `children` sit after
 * Browse (Use this folder).
 */
export function PathField({
  host,
  label,
  value,
  onChange,
  onEnter,
  onUse,
  children,
}: {
  host: Host
  label: string
  value: string
  onChange: (path: string) => void
  onEnter?: (path: string) => void
  /** A git repository picked in Browse is used as it is (no listing inside it). */
  onUse?: (path: string) => void
  children?: ReactNode
}) {
  const [browsing, setBrowsing] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  // Unfocused, a long path shows its end: the folder's own name.
  useEffect(() => {
    const el = box.current
    const input = el?.querySelector('input')
    if (!el || !input) return
    const end = () => {
      input.scrollLeft = input.scrollWidth
    }
    if (document.activeElement !== input) end()
    el.addEventListener('focusout', end)
    return () => el.removeEventListener('focusout', end)
  }, [value])
  return (
    <div className="iii-cloud-add-field">
      <div className="iii-cloud-add-pathrow">
        {/* An input shows the start of its text; unfocused, a long path shows its end (the folder's own name). */}
        <div className="iii-cloud-add-pathbox" ref={box}>
          <Input
            className="iii-cloud-add-path"
            aria-label={label}
            spellCheck={false}
            placeholder="~/workspaces/my-project"
            value={value}
            onChange={onChange}
            onKeyDown={(e) => {
              if (e.key === 'Enter') onEnter?.(value.trim())
            }}
          />
          {onEnter ? (
            <span className="iii-cloud-add-enter" aria-hidden>
              Enter to open
            </span>
          ) : null}
        </div>
        <Button variant="secondary" aria-expanded={browsing} onClick={() => setBrowsing(!browsing)}>
          <Folder aria-hidden />
          Browse
        </Button>
        {children}
      </div>
      {browsing ? (
        <FolderBrowser
          host={host}
          from={value}
          onChoose={(p) => {
            onChange(tilde(p))
            onEnter?.(p)
            setBrowsing(false)
          }}
          onUse={
            onUse
              ? (p) => {
                  onChange(tilde(p))
                  onUse(p)
                  setBrowsing(false)
                }
              : undefined
          }
        />
      ) : null}
    </div>
  )
}

/** What a row of Add a project says about itself: a green check, a cloud, or plain words. */
export function Where({ kind, children }: { kind: 'machine' | 'cloud' | 'plain'; children: ReactNode }) {
  return (
    <span className="iii-cloud-add-where" data-kind={kind}>
      {kind === 'machine' ? <Check aria-hidden /> : kind === 'cloud' ? <Cloud aria-hidden /> : null}
      {children}
    </span>
  )
}

/**
 * One row of a list of Add a project: a ListRow with the folder tile. With `onPick` the whole row is its button
 * (`chevron` closes it, on by default); without, `end` may hold its own button. `children` open under the row (the
 * folder of a project). A `dim` row is faint whole.
 */
export function AddRow({
  name,
  sub,
  end,
  onPick,
  chevron = true,
  busy,
  dim,
  children,
}: {
  name: ReactNode
  sub?: ReactNode
  end?: ReactNode
  onPick?: () => void
  chevron?: boolean
  busy?: boolean
  dim?: boolean
  children?: ReactNode
}) {
  return (
    <li className="iii-cloud-listrow-item" data-dim={dim ? '' : undefined}>
      <ListRow
        size="lg"
        lead={
          <Tile>
            <FolderGit2 />
          </Tile>
        }
        name={name}
        sub={sub}
        end={end}
        chevron={!!onPick && chevron}
        onClick={onPick}
        disabled={busy}
      />
      {children}
    </li>
  )
}
