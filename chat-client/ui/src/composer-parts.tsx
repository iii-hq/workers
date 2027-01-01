/** What stands around the words of the field: who writes and by what rule, what is offered, and the files that go along. */

import { IconButton, uiClasses } from '@iii-dev/console-ui'
import {
  Bell,
  Clock,
  Hash,
  Lock,
  LogOut,
  PenLine,
  Send,
  Terminal,
  TriangleAlert,
  User,
  UserPlus,
  Users,
  VolumeX,
  X,
} from '@iii-workers/icons'
import { type ComponentType, Fragment, type Ref, useEffect, useRef } from 'react'
import type { Conversation } from './api'
import { Avatar } from './bits'
import { type Choice, LISTS } from './complete'
import { Custom } from './custom'
import type { Pending } from './drafts'
import { FileGlyph } from './files'
import type { Look } from './look'
import { useScreen } from './screen'
import { sizeOf } from './size'

/** Behind the field, where a conversation has a rule: who writes there, and what the rule is. */
export function Tray({ conversation }: { conversation: Conversation }) {
  const { me } = useScreen()
  if (conversation.kind === 'open' || !me) return null
  return (
    <div className="tc-tray">
      <Avatar person={me} size="xs" />
      <span className="tc-tray__who">{me.display_name}</span>
      <span
        className="tc-tray__rule"
        title="Only the people in this conversation can read it. The server keeps it encrypted."
      >
        <Lock size={16} /> Encrypted end to end
      </span>
    </div>
  )
}

/** The words as they will look, under those of the field, which are not drawn then: both have each letter in one place. */
export function Words({ look, ref }: { look: readonly Look[]; ref: Ref<HTMLDivElement> }) {
  let at = 0
  return (
    <div aria-hidden className="tc-look" dir="auto" ref={ref}>
      {look.map(({ text, as }) => {
        const key = at
        at += text.length
        return as.length > 0 ? (
          <span data-as={as.join(' ')} key={key}>
            {text}
          </span>
        ) : (
          <Fragment key={key}>{text}</Fragment>
        )
      })}
      {/* A line that was just begun is as high as any. */}
      {'\n'}
    </div>
  )
}

const COMMANDS: Record<string, ComponentType<{ size?: number }>> = {
  me: PenLine,
  msg: Send,
  invite: UserPlus,
  topic: Hash,
  remind: Clock,
  status: User,
  pause: Bell,
  mute: VolumeX,
  leave: LogOut,
}

function Glyph({ of: c }: { of: Choice }) {
  if (c.person) return <Avatar person={c.person} size="sm" />
  if (c.team) return <Custom emoji={c.team} />
  if (c.emoji) return <span className="tc-choice__glyph">{c.emoji}</span>
  const Icon = c.command ? (COMMANDS[c.key] ?? Terminal) : c.tells === undefined ? Hash : Users
  return (
    <span className="tc-choice__glyph">
      <Icon size={18} />
    </span>
  )
}

/** The mark is written already, and over the list it says what it is of. How a command goes on is in its title. */
const nameOf = (c: Choice) => (c.command ? c.key : c.tells === undefined ? c.label : c.label.replace(/^@/, ''))

/** What completes the word at the caret. */
export function Choices({
  id,
  mark,
  choices,
  at,
  onAt,
  onChoose,
}: {
  id: string
  mark: string
  choices: readonly Choice[]
  at: number
  onAt: (at: number) => void
  onChoose: (choice: Choice) => void
}) {
  const list = useRef<HTMLDivElement>(null)
  useEffect(() => {
    list.current?.querySelectorAll('[role="option"]')[at]?.scrollIntoView?.({ block: 'nearest' })
  }, [at])
  return (
    <div aria-label={LISTS[mark]} className="tc-choices" id={`choices-${id}`} ref={list} role="listbox">
      <p aria-hidden className={`tc-choices__name ${uiClasses.eyebrow}`}>
        {LISTS[mark]}
      </p>
      {choices.map((choice, i) => (
        <button
          aria-selected={i === at}
          className="tc-choice"
          id={`choice-${id}-${i}`}
          key={choice.key}
          onClick={() => onChoose(choice)}
          onMouseDown={(e) => e.preventDefault()}
          onMouseMove={() => i !== at && onAt(i)}
          role="option"
          type="button"
        >
          <Glyph of={choice} />
          <span className="tc-choice__label" title={choice.command ? choice.label : undefined}>
            {nameOf(choice)}
          </span>
          <span className="tc-choice__hint">{choice.hint}</span>
        </button>
      ))}
    </div>
  )
}

/** The files that go with the message: each on its way, there, or why it cannot go. */
export function Uploads({ files, onOut }: { files: readonly Pending[]; onOut: (key: string) => void }) {
  return (
    <ul className="tc-uploads">
      {files.map((f) => (
        <li className="tc-upload" data-error={f.error ? '' : undefined} key={f.key}>
          <span className="tc-upload__picture">
            {f.error ? (
              <TriangleAlert size={20} />
            ) : f.preview ? (
              <img alt="" src={f.preview} />
            ) : (
              <FileGlyph file={f} size={20} />
            )}
          </span>
          <span className="tc-upload__about">
            <span className="tc-upload__name" title={f.name}>
              {f.name}
            </span>
            <span className="tc-upload__state" title={f.error ?? undefined}>
              {f.error ?? (f.added ? sizeOf(f.size) : `${Math.round(f.progress * 100)}% of ${sizeOf(f.size)}`)}
            </span>
          </span>
          <IconButton label={`Take ${f.name} out`} onClick={() => onOut(f.key)} size="xs" type="button">
            <X size={16} />
          </IconButton>
          {f.added || f.error ? null : <i className="tc-upload__part" style={{ width: `${f.progress * 100}%` }} />}
        </li>
      ))}
    </ul>
  )
}
