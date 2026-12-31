'use client'

import { ArrowRight, X } from '@iii-workers/icons'
import { type FormEvent, useId, useRef, useState } from 'react'
import { track } from '@/lib/analytics'
import type { Hue } from '@/lib/hues'
import type { Effort } from '@/playground/types'
import { Figure } from '../figure'
import { DOORS, type Door } from './seats'
import type { Seat } from './use-playground'

const HUES: Record<Door['id'], Hue> = { anthropic: 'orange', openai: 'teal', deepseek: 'indigo' }
const EFFORTS: { id: Effort; title: string }[] = [
  { id: 'low', title: 'Quick' },
  { id: 'medium', title: 'Normal' },
  { id: 'high', title: 'Careful' },
]

/** Asks for a key and tries it. The key goes into the provider it makes and nowhere else: no state, no storage. */
function KeyForm({ door, onSeat }: { door: Door; onSeat: (seat: Seat) => void }) {
  const input = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const id = useId()
  const connect = async (e: FormEvent) => {
    e.preventDefault()
    const key = input.current?.value.trim()
    if (!key || busy) return
    setBusy(true)
    setError(null)
    try {
      const provider = await door.open(key)
      const models = await provider.models()
      if (!models.length) throw new Error('This key has no model that can do this.')
      if (input.current) input.current.value = ''
      track('playground_key', { by: door.id, works: true })
      onSeat({ provider, model: models[0], models, effort: 'medium' })
    } catch (err) {
      track('playground_key', { by: door.id, works: false })
      setError(err instanceof Error ? err.message : String(err))
      setBusy(false)
    }
  }
  return (
    <form className="key-form" onSubmit={connect}>
      <label htmlFor={id}>Your {door.title} key</label>
      <span className="key-row">
        <input
          ref={input}
          id={id}
          type="password"
          placeholder={door.looks}
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
          data-1p-ignore
          data-lpignore="true"
          aria-invalid={error ? true : undefined}
          aria-describedby={`${id}-tip`}
        />
        <button type="submit" className="btn btn-on" disabled={busy}>
          {busy ? 'Trying it' : 'Connect'}
        </button>
      </span>
      {error ? (
        <p className="key-error" role="alert">
          {error}
        </p>
      ) : null}
      <p className="key-tip" id={`${id}-tip`}>
        {door.tip}{' '}
        <a href={door.keys} target="_blank" rel="noreferrer noopener">
          Make a key
        </a>
      </p>
    </form>
  )
}

/** Who builds: one written in advance, or a provider on the visitor's own key. */
export function SeatDoors({
  open,
  onOpen,
  seat,
  onSeat,
  onModel,
}: {
  /** The door that stands open: a provider's, or null for the one without a key. */
  open: Door['id'] | null
  onOpen: (id: Door['id'] | null) => void
  seat: Seat | null
  onSeat: (seat: Seat | null) => void
  onModel: (model: string, effort: Effort) => void
}) {
  const connected = seat ? (seat.provider.id as Door['id']) : null
  return (
    <div className="seats">
      <section className="seat h-yellow" data-open={open === null || undefined}>
        <button
          type="button"
          className="seat-head"
          aria-expanded={open === null}
          onClick={() => {
            onOpen(null)
            if (seat) onSeat(null)
          }}
        >
          No key
        </button>
        <div className="seat-body">
          <p>
            The model’s part was written in advance, mistakes included. The rest happens for real: the loop, the
            compiler, the app. It knows the four ideas above.
          </p>
        </div>
        <Figure className="seat-fig" asleep={open !== null} />
      </section>
      {DOORS.map((door, i) => {
        const is = open === door.id
        return (
          <section key={door.id} className={`seat h-${HUES[door.id]}`} data-open={is || undefined}>
            <button type="button" className="seat-head" aria-expanded={is} onClick={() => onOpen(door.id)}>
              {door.title}
            </button>
            {is ? (
              <div className="seat-body">
                {seat && connected === door.id ? (
                  <div className="seat-ready">
                    <p>Connected. Your key is in this tab’s memory and goes only to {door.host}.</p>
                    <span className="seat-picks">
                      <label>
                        Model
                        <select value={seat.model} onChange={(e) => onModel(e.target.value, seat.effort)}>
                          {seat.models.map((m) => (
                            <option key={m}>{m}</option>
                          ))}
                        </select>
                      </label>
                      <label>
                        Care
                        <select value={seat.effort} onChange={(e) => onModel(seat.model, e.target.value as Effort)}>
                          {EFFORTS.map((e) => (
                            <option key={e.id} value={e.id}>
                              {e.title}
                            </option>
                          ))}
                        </select>
                      </label>
                    </span>
                    <button type="button" className="btn btn-on" onClick={() => onSeat(null)}>
                      <X size={16} aria-hidden />
                      Forget the key
                    </button>
                  </div>
                ) : (
                  <KeyForm door={door} onSeat={onSeat} />
                )}
              </div>
            ) : null}
            <Figure className="seat-fig" asleep={!is} delay={(i + 1) * 0.6} />
          </section>
        )
      })}
    </div>
  )
}

/** The seats over the bench, to change who builds in the middle of it. */
export function SeatDialog({ children, onClose }: { children: React.ReactNode; onClose: () => void }) {
  return (
    <dialog
      className="seat-dialog"
      aria-label="Who builds it"
      ref={(el) => {
        if (el && !el.open) el.showModal()
      }}
      onClose={onClose}
      onClick={(e) => {
        if (e.target === e.currentTarget) e.currentTarget.close()
      }}
      onKeyDown={() => {}}
    >
      <div className="seat-dialog-in">
        <header>
          <h2 className="pixel">Who builds it?</h2>
          <form method="dialog">
            <button type="submit" className="btn btn-main">
              Go on
              <ArrowRight size={18} aria-hidden />
            </button>
          </form>
        </header>
        {children}
      </div>
    </dialog>
  )
}
