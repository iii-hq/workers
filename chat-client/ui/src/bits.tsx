import {
  Button,
  IconButton,
  SettingsField,
  SettingsList,
  ShadcnAvatar,
  ShadcnAvatarFallback,
  ShadcnAvatarImage,
  Switch,
} from '@iii-dev/console-ui'
import { copyText, formatDateTime } from '@iii-dev/console-ui/format'
import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { Check, Copy } from '@iii-workers/icons'
import { type ComponentProps, type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { PersonRef } from './api'
import { hueOf } from './hue'
import { sameDay } from './order'
import { useScreen } from './screen'

function initials(name: string): string {
  const words = name.split(/[\s._-]+/).filter(Boolean)
  const letters =
    words.length > 1 ? [words[0], words[words.length - 1]].map((w) => [...w][0]) : [...(words[0] ?? '?')].slice(0, 2)
  return letters.join('').toUpperCase()
}

/** Beside a name in a list a face is too small for letters: there it is only the colour. */
export type FaceSize = 'xs' | 'sm' | 'lg'

/** A person's picture, else the letters of their name on the colour they have everywhere. */
export function Face({
  name,
  of = name,
  url,
  size,
}: {
  name: string
  /** The name they have on the team, which their colour comes from. */
  of?: string
  url?: string | null
  size?: FaceSize
}) {
  return (
    <ShadcnAvatar aria-hidden className="tc-avatar" data-face={size} data-hue={hueOf(of)}>
      {url ? <ShadcnAvatarImage alt="" referrerPolicy="no-referrer" src={url} /> : null}
      <ShadcnAvatarFallback className="tc-avatar__letters">
        <span>{initials(name)}</span>
      </ShadcnAvatarFallback>
    </ShadcnAvatar>
  )
}

export function Avatar({ person, size }: { person: PersonRef; size?: FaceSize }) {
  const { people } = useScreen()
  return (
    <Face
      name={person.display_name}
      of={person.name}
      size={size}
      url={people.find((p) => p.name === person.name)?.avatar_url}
    />
  )
}

/** Who is no person has two eyes and no name of a colour: a program, or an agent. */
export const AgentFace = ({ size }: { size?: FaceSize }) => <span aria-hidden className="tc-agent" data-face={size} />

/**
 * What is not a person stands on a square where a person has a face: a channel, a machine, a file. `own`: it says where
 * one is, in the chat's own colour.
 */
export function Tile({ size, own, children }: { size?: 'sm' | 'lg'; own?: boolean; children: ReactNode }) {
  return (
    <span aria-hidden className="tc-tile" data-own={own ? '' : undefined} data-size={size}>
      {children}
    </span>
  )
}

/** How many: up to where a number says something. */
export const Count = ({ of, plain }: { of: number; plain?: boolean }) => (
  <span className="tc-count" data-plain={plain ? '' : undefined}>
    {of > 99 ? '99+' : of}
  </span>
)

/** One thing that is on or off, on a card of its own, as in the console's settings. */
export function SwitchRow({
  label,
  description,
  checked,
  onChange,
  ...rest
}: Omit<ComponentProps<typeof SettingsList>, 'onChange'> & {
  label: ReactNode
  description: ReactNode
  checked: boolean
  onChange: (checked: boolean) => void
}) {
  return (
    <SettingsList {...rest} className="tc-switch">
      <SettingsField
        controlSize="fit"
        description={description}
        label={label}
        layout="inline"
        renderControl={(control) => (
          <Switch {...control} checked={checked} onChange={(e) => onChange(e.target.checked)} />
        )}
      />
    </SettingsList>
  )
}

/** Dates and times as the person chose them for the whole console. */
export function useWhen() {
  const format = useDateTimeFormat()
  const time = useCallback(
    (at: number) => formatDateTime(at, { date: false, time: { hour: 'numeric', minute: '2-digit' } }, format),
    [format],
  )
  const full = useCallback(
    (at: number) => `${formatDateTime(at, { date: { dateStyle: 'full' }, time: false }, format)}, ${time(at)}`,
    [format, time],
  )
  const day = useCallback((at: number) => {
    const now = Date.now()
    if (sameDay(at, now)) return 'Today'
    if (sameDay(at, now - 86_400_000)) return 'Yesterday'
    const year = new Date(at).getFullYear() === new Date(now).getFullYear() ? {} : { year: 'numeric' as const }
    return new Date(at).toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long', ...year })
  }, [])
  /** The time today, else the day. */
  const short = useCallback(
    (at: number) => {
      if (sameDay(at, Date.now())) return time(at)
      if (sameDay(at, Date.now() - 86_400_000)) return 'Yesterday'
      return formatDateTime(at, { date: { day: 'numeric', month: 'short' }, time: false }, format)
    },
    [format, time],
  )
  /** As in a sentence: "today", "yesterday", "on Jan 3". */
  const ago = useCallback(
    (at: number) => {
      const word = day(at).toLowerCase()
      return word === 'today' || word === 'yesterday' ? word : `on ${short(at)}`
    },
    [day, short],
  )
  return { time, full, day, short, ago }
}

/** A button that can not be pressed again before what it does is done. */
export function ActButton({
  onAct,
  disabled,
  ...rest
}: Omit<ComponentProps<typeof Button>, 'onClick'> & { onAct: () => unknown }) {
  const [busy, setBusy] = useState(false)
  const here = useRef(true)
  useEffect(() => {
    here.current = true
    return () => {
      here.current = false
    }
  }, [])
  return (
    <Button
      {...rest}
      disabled={disabled || busy}
      onClick={async () => {
        setBusy(true)
        try {
          await onAct()
        } finally {
          if (here.current) setBusy(false)
        }
      }}
    />
  )
}

function useCopy(text: string) {
  const [copied, setCopied] = useState(false)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  const copy = async () => {
    if (!(await copyText(text))) return
    setCopied(true)
    clearTimeout(timer.current)
    timer.current = setTimeout(() => setCopied(false), 1_600)
  }
  return { copied, copy, icon: copied ? <Check size={16} /> : <Copy size={16} /> }
}

export function CopyButton({ text, label, size = 'sm' }: { text: string; label: string; size?: 'xs' | 'sm' }) {
  const { copied, copy, icon } = useCopy(text)
  return (
    <IconButton label={copied ? 'Copied' : label} onClick={copy} size={size}>
      {icon}
    </IconButton>
  )
}

/** For a text nobody reads, such as a long link. */
export function CopyTextButton({ text, label }: { text: string; label: string }) {
  const { copied, copy, icon } = useCopy(text)
  return (
    <Button onClick={copy} size="sm" variant="secondary">
      {icon} {copied ? 'Copied' : label}
    </Button>
  )
}

/** "Ana", "Ana and Bia", "Ana, Bia and 3 others". */
/** As long as a line says that something was done. Later it would look like news. */
const SAID = 10_000

export function useGoes(said: unknown, away: () => void) {
  const last = useRef(away)
  last.current = away
  useEffect(() => {
    if (!said) return
    const timer = setTimeout(() => last.current(), SAID)
    return () => clearTimeout(timer)
  }, [said])
}

/** `Ana`, where there is little room; "you" for the person themselves. The whole name is in the title beside it. */
export const firstName = (p: PersonRef, me?: string) => (p.name === me ? 'you' : p.display_name.split(/\s+/)[0])

export function namesOf(people: readonly PersonRef[], most = 2): string {
  const names = people.map((p) => p.display_name)
  if (names.length <= 1) return names[0] ?? ''
  if (names.length <= most) return `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
  const rest = names.length - most
  return `${names.slice(0, most).join(', ')} and ${rest} ${rest === 1 ? 'other' : 'others'}`
}
