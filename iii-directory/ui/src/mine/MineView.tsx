import { Button, type Host, StatusPanel } from '@iii-dev/console-ui'
import { type ReactNode, useEffect, useState } from 'react'
import { Loading } from '../lib/widgets'
import { OpenSetup } from './OpenSetup'
import { SaveSetup } from './SaveSetup'
import { SetupList } from './SetupList'
import { missingFunction, older, type Result } from './setup'
import { Outcome, TakeBack } from './TakeBack'

export interface MineItem {
  // An older worker can list items without being able to save them.
  id?: string
  kind: 'instruction' | 'learned_instructions' | 'memories' | 'skill' | 'agent' | 'setting' | 'secret'
  name: string
  worker: string
  description?: string
  entry?: string
  count?: number
  updated_at?: number
}

export interface MineListing {
  items: MineItem[]
  unread: { worker: string; reason: 'not_installed' | 'failed' }[]
  // The last file taken over here, while it can be taken back.
  way_back?: { id: string; at: number }
}

export interface MineProps {
  host: Host
  nav: ReactNode
  onOpenEntry: (collection: 'agents' | 'skills', key: string) => void
}

export function MineView({ host, nav, onOpenEntry }: MineProps) {
  const [result, setResult] = useState<MineListing | 'older' | 'failed' | null>(null)
  const [attempt, setAttempt] = useState(0)
  const [step, setStep] = useState<'list' | 'save' | 'open'>('list')
  const [outcome, setOutcome] = useState<(Result & { back: boolean; reload: boolean }) | null>(null)
  function finish(result: Result, back: boolean, reload: boolean) {
    setOutcome({ ...result, back, reload })
    setStep('list')
    setResult(null)
    setAttempt((n) => n + 1)
  }
  const close = () => setStep('list')
  useEffect(() => {
    let current = true
    host.iii.call<MineListing>('directory::mine::list', {}).then(
      (listing) => {
        if (current) setResult(listing)
      },
      (error) => {
        if (current) setResult(missingFunction(error) ? 'older' : 'failed')
      },
    )
    return () => {
      current = false
    }
  }, [host, attempt])

  const retry = (
    <Button
      variant="ghost"
      size="sm"
      onClick={() => {
        setResult(null)
        setAttempt((n) => n + 1)
      }}
    >
      Try again
    </Button>
  )

  return (
    <section className="dir-doc dir-kit-doc dir-mine" aria-label="My setup">
      <div className="dir-mine-tabs">{nav}</div>
      <div className="dir-ui-kit-scroll" key={step}>
        {step === 'open' ? (
          <OpenSetup host={host} close={close} finish={(result, reload) => finish(result, false, reload)} />
        ) : step === 'save' && result && typeof result !== 'string' ? (
          <SaveSetup host={host} listing={result} close={close} />
        ) : (
          <>
            {outcome && <Outcome {...outcome} />}
            <div className="dir-mine-actions">
              <Button variant="secondary" size="sm" onClick={() => setStep('open')}>
                Open a file
              </Button>
              {result && typeof result !== 'string' && (
                <Button variant="secondary" size="sm" onClick={() => setStep('save')}>
                  Save as a file
                </Button>
              )}
              {result && typeof result !== 'string' && (
                <TakeBack
                  host={host}
                  wayBack={result.way_back}
                  finish={(result, reload) => finish(result, true, reload)}
                />
              )}
            </div>
            <p className="dir-ui-kit-lede">What in this iii is yours: it isn't part of a project or of this machine.</p>
            {result === null ? (
              <Loading label="Loading your setup" />
            ) : result === 'older' ? (
              <StatusPanel variant="info" headline={older} />
            ) : result === 'failed' ? (
              <StatusPanel variant="alert" headline="Couldn’t load your setup." action={retry} />
            ) : (
              <SetupList listing={result} host={host} onOpenEntry={onOpenEntry} retry={retry} />
            )}
          </>
        )}
      </div>
    </section>
  )
}
