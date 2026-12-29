import {
  Button, Eyebrow, type Host, ShadcnSelect, ShadcnSelectContent, ShadcnSelectItem,
  ShadcnSelectTrigger, ShadcnSelectValue, Skeleton, StatusPanel,
} from '@iii-dev/console-ui'
import { BadgeCheck } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import { errorText, kitsApi } from './api'
import { BackButton } from './parts'
import type { RegistryInfo } from './registry'

export function Release({ host, id, version, installed, pending, busy, updating, error, clearError, backLabel, back, review }: {
  host: Host
  id: string
  version?: string
  installed?: string
  pending: (version: string) => boolean
  busy: boolean
  updating: boolean
  error: string | null
  clearError: () => void
  backLabel: string
  back: () => void
  review: (version: string) => void
}) {
  const [request, setRequest] = useState({ version })
  const [info, setInfo] = useState<RegistryInfo>()
  const [failure, setFailure] = useState<string>()
  const title = useRef<HTMLHeadingElement>(null)
  const focused = useRef<typeof request | null>(null)
  useEffect(() => {
    if (focused.current === request) return
    focused.current = request
    title.current?.focus()
  }, [request])
  useEffect(() => {
    let current = true
    kitsApi(host).release(id, request.version).then(
      result => {
        if (!current) return
        setInfo(result)
        setFailure(undefined)
      },
      reason => { if (current) setFailure(errorText(reason)) },
    )
    return () => { current = false }
  }, [host, id, request])
  const load = (next?: string) => {
    clearError()
    setInfo(undefined)
    setFailure(undefined)
    setRequest({ version: next })
  }
  const kit = info?.kit
  const versions = info && kit ? [...new Set([kit.version, ...info.versions.map(v => v.version)])] : []
  const groups = kit ? [
    { label: 'Profiles', items: kit.agents.map(a => ({ id: a.id, name: a.name, description: a.description })) },
    { label: 'Skills', items: kit.skills.map(s => ({ id: s.id, name: s.title, description: s.description })) },
    { label: 'Workers', items: kit.workers.map(w => ({ id: w.name, name: [w.range, w.resolved].filter(Boolean).join(' → '), description: w.description })) },
  ] : []
  return (
    <div className="dir-ui-kit-screen dir-catalog">
      <header className="dir-ui-kit-head">
        <div className="dir-ui-kit-head-top"><BackButton label={backLabel} onClick={back} /></div>
        <h2 ref={title} tabIndex={-1} className="dir-ui-kit-title">{id}</h2>
        {kit ? <div className="dir-ui-kit-meta">
          <span className="dir-ui-kit-author">by {kit.author.name || kit.author.handle}
            {kit.author.verified ? <BadgeCheck className="dir-ui-kit-verified" aria-label="verified author" /> : null}
          </span>
          {kit.license ? <span>{kit.license}</span> : null}
          {installed ? <span>Installed {installed}</span> : null}
        </div> : null}
      </header>
      <div className="dir-ui-kit-scroll">
        {failure ? <StatusPanel variant="warn" headline="Unable to load this release" detail={failure}
          action={<Button variant="ghost" onClick={() => load(request.version)}>Try again</Button>} /> : !kit ? (
          <div role="status">Loading kit…<Skeleton /></div>
        ) : <>
          <div className="dir-ui-kit-head-top">
            {versions.length > 1 ? (
              <ShadcnSelect value={kit.version} disabled={busy} onValueChange={v => { if (v && v !== kit.version) load(v) }}>
                <ShadcnSelectTrigger aria-label="Version"><ShadcnSelectValue /></ShadcnSelectTrigger>
                <ShadcnSelectContent>{versions.map(v => <ShadcnSelectItem value={v} key={v}>{v}</ShadcnSelectItem>)}</ShadcnSelectContent>
              </ShadcnSelect>
            ) : <span className="dir-mono">{kit.version}</span>}
          </div>
          {kit.description ? <p>{kit.description}</p> : null}
          {groups.map(group => <section key={group.label} aria-label={group.label}>
            <Eyebrow as="div">{group.label} ({group.items.length})</Eyebrow>
            {group.items.map(item => <div className="dir-release-item" key={item.id}>
              <span className="dir-mono">{item.id}</span> {item.name !== item.id ? item.name : null}
              {item.description ? <div className="dir-ui-kit-fine">{item.description}</div> : null}
            </div>)}
          </section>)}
        </>}
      </div>
      {kit ? <footer className="dir-ui-kit-foot">
        {error ? <span role="alert" className="dir-field-error">{error}</span> : null}
        <span className="dir-ui-kit-foot-gap" />
        {installed ? <Button variant="ghost" onClick={back}>Back to results</Button> : (
          <Button variant="primary" disabled={busy || updating} onClick={() => review(kit.version)}>
            {busy ? 'Planning…' : pending(kit.version) ? 'Continue review' : 'Review install'}
          </Button>
        )}
      </footer> : null}
    </div>
  )
}
