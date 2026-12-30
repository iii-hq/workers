/**
 * The lens (work-B §6.1): a vertical path of pills from the origin down to the
 * item, then fans for what runs inside it and what uses it.
 *
 * Props:
 *   lens     the LensModel (`lensOf`)
 *   onOpen   open the detail of a pill (a path step or a fan entry)
 */

import { Bot, Box, Calendar, CircleDashed, Cloud, Globe, Mail, MessageSquare, Send, ShieldCheck, SquareTerminal, Terminal, Ticket, Workflow, X } from '@iii-workers/icons'
import type { LucideIcon } from '@iii-workers/icons'
import type { OriginKey } from './company'
import { isTerminalAgent, isTicket } from './company'
import { glyphOf } from './model'
import { type LensModel, type LensPill, pillText } from './model-detail'

const ORIGIN_ICON: Record<OriginKey | 'outside', LucideIcon> = {
  you: ShieldCheck,
  chat: MessageSquare,
  slack: MessageSquare,
  telegram: Send,
  whatsapp: MessageSquare,
  email: Mail,
  ticket: Ticket,
  schedule: Calendar,
  cloud: Cloud,
  terminal: Terminal,
  outside: CircleDashed,
}

function kindIcon(kind: string): LucideIcon {
  if (isTicket(kind)) return Ticket
  if (isTerminalAgent(kind)) return Bot
  switch (glyphOf(kind)) {
    case 'agent':
      return Bot
    case 'workflow':
      return Workflow
    case 'shell':
      return SquareTerminal
    case 'browser':
      return Globe
    case 'schedule':
      return Calendar
    default:
      return Box
  }
}

function Pill({
  pill,
  icon,
  role,
  onOpen,
}: {
  pill: { name: string; kind?: string; ended?: boolean; note?: string | null; head?: string; tail?: string | null; id?: string }
  icon: LucideIcon
  role: 'origin' | 'step' | 'self' | 'child' | 'used'
  onOpen?: () => void
}) {
  const Icon = icon
  const body = (
    <>
      <span className="cp-ui-lp-g">
        <Icon size={16} />
      </span>
      <span className="cp-ui-lp-t">
        <span className={`cp-ui-lp-n ${pill.ended ? 'is-ended' : ''}`}>{pill.head ?? pill.name}</span>
        {pill.tail && <span className="cp-ui-lp-s">{pill.tail}</span>}
      </span>
    </>
  )
  const cls = `cp-ui-lp is-${role} ${pill.ended ? 'is-ended' : ''}`
  return onOpen ? (
    <button type="button" className={cls} onClick={onOpen}>
      {body}
    </button>
  ) : (
    <div className={cls} aria-current={role === 'self' ? 'true' : undefined}>
      {body}
    </div>
  )
}

function Link({ kind }: { kind: 'solid' | 'flow' | 'cut' | 'dashed' }) {
  return (
    <span className={`cp-ui-ll is-${kind}`} aria-hidden>
      {kind === 'cut' && <X size={16} />}
    </span>
  )
}

function pillFor(p: LensPill) {
  const { head, tail } = pillText(p)
  return { name: p.name, kind: p.kind, ended: p.ended, head, tail, id: p.id }
}

export function Lens({
  lens,
  onOpen,
  label,
  originName,
}: {
  lens: LensModel
  onOpen: (id: string) => void
  label: string
  /** Names the origin pill (the schedule that started it) in place of its kind. */
  originName?: string | null
}) {
  return (
    <div className="cp-ui-lens" role="group" aria-label={label}>
      <Pill pill={{ name: originName ?? lens.origin.label }} icon={ORIGIN_ICON[lens.origin.key]} role="origin" />
      {lens.steps.map((s, i) => {
        const last = i === lens.steps.length - 1
        return (
          <div key={s.id} className="cp-ui-lens-r">
            <Link kind={s.ended ? 'solid' : 'flow'} />
            <Pill pill={pillFor(s)} icon={kindIcon(s.kind)} role="step" onOpen={() => onOpen(s.id)} />
            {last && lens.cut && (
              <>
                <Link kind="cut" />
              </>
            )}
          </div>
        )
      })}
      <div className="cp-ui-lens-r">
        <Link kind={lens.cut ? 'cut' : 'flow'} />
        <Pill pill={{ name: lens.self.name, head: lens.self.name, tail: lens.self.note ?? null, kind: lens.self.kind }} icon={kindIcon(lens.self.kind)} role="self" />
      </div>
      {(lens.children.length > 0 || lens.usedBy.length > 0 || lens.cut) && (
        <div className="cp-ui-lens-fans">
          {lens.children.length > 0 && (
            <div className="cp-ui-fan">
              <span className="iii-ui-eyebrow">{`Runs inside it · ${lens.children.length}`}</span>
              {lens.children.map((c) => (
                <div key={c.id} className="cp-ui-lens-r is-fan">
                  <Link kind="solid" />
                  <Pill pill={pillFor(c)} icon={kindIcon(c.kind)} role="child" onOpen={() => onOpen(c.id)} />
                </div>
              ))}
            </div>
          )}
          <div className="cp-ui-fan">
            <span className="iii-ui-eyebrow">{lens.usedBy.length > 0 ? `Used by ${lens.usedBy.length}` : 'Used by'}</span>
            {lens.usedBy.length === 0 ? (
              <span className="cp-ui-meta cp-ui-fan-none">Nothing uses it.</span>
            ) : (
              lens.usedBy.map((c) => (
                <div key={c.id} className="cp-ui-lens-r is-fan">
                  <Link kind="dashed" />
                  <span className="cp-ui-lp-lbl">used by</span>
                  <Pill pill={pillFor(c)} icon={kindIcon(c.kind)} role="used" onOpen={() => onOpen(c.id)} />
                </div>
              ))
            )}
          </div>
        </div>
      )}
    </div>
  )
}
