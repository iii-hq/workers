/** What a fix did here with no approval (D-122): each file it changed and each time it sent the fix, in their order. */

import { StatusPanel, WorkerConfigurationDialog } from '@iii-dev/console-ui'
import { ArrowUp, FilePen, Settings2 } from '@iii-workers/icons'
import { useState } from 'react'
import type { DetailSnapshot } from './api'
import { Button } from './held'
import { aloneTurns } from './model-detail'
import { CountTile } from './ui'

export const hhmm = (t: number) => new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false })
const times = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`
/** The marks of one turn that are drawn; the number under them is always the whole. */
const MARKS = 24

export function DoneAlone({ alone, agent, narrow = false }: { alone: DetailSnapshot['alone']; agent: boolean; narrow?: boolean }) {
  const [settings, setSettings] = useState(false)
  if (!alone) return agent ? <StatusPanel variant="warn" headline="Couldn't read what it did without asking" detail="Its chat has it." /> : null
  const turns = aloneTurns(alone.entries)
  if (turns.length === 0) return null
  const changes = turns.reduce((n, t) => n + t.changes, 0)
  const sent = turns.filter((t) => t.sent != null).length
  const said = turns.flatMap((t) => [t.changes > 0 && times(t.changes, 'file change', 'file changes'), t.sent != null && `sent at ${hhmm(t.sent)}`]).filter(Boolean)
  return (
    <section className="cp-ui-pnl" aria-label="Without asking you">
      <div className="cp-ui-pnl-h">
        <span className="cp-ui-pnl-t">Without asking you</span>
        <Button className={`cp-ui-sp cp-ui-own-ask${narrow ? ' is-narrow' : ''}`} size="sm" variant="secondary" onClick={() => setSettings(true)}>
          <Settings2 size={16} />
          Always ask
        </Button>
      </div>
      <div className="cp-ui-pnl-b">
        <div className="cp-ui-own-n">
          {changes > 0 && <CountTile tone="keep" icon={<FilePen size={16} />} n={changes} word={changes === 1 ? 'file change' : 'file changes'} />}
          {sent > 0 && <CountTile tone="keep" icon={<ArrowUp size={16} />} n={sent} word="sent to GitHub" />}
        </div>
        <div className="cp-ui-own" role="img" aria-label={`In order: ${said.join(', ')}`}>
          {turns.map((t) => (
            <span key={t.key} className="cp-ui-own-turn">
              {t.changes > 0 && (
                <span className="cp-ui-own-col">
                  <span className="cp-ui-own-marks">
                    {Array.from({ length: Math.min(t.changes, MARKS) }, (_, i) => (
                      <i key={i} />
                    ))}
                  </span>
                  <em>{t.changes}</em>
                </span>
              )}
              {t.sent != null && (
                <span className="cp-ui-own-col">
                  <b>
                    <ArrowUp size={16} />
                  </b>
                  <em>{hhmm(t.sent)}</em>
                </span>
              )}
            </span>
          ))}
        </div>
        {alone.cursor && <p className="cp-ui-meta">There is more before these.</p>}
      </div>
      <WorkerConfigurationDialog configurationId={settings ? 'approval-gate' : null} onClose={() => setSettings(false)} />
    </section>
  )
}
