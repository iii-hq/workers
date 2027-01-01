import { Button, EmptyState, Eyebrow, type Host, List, ListItem, StatusPanel } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { ChevronRight } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { Loading, Row } from '../lib/widgets'
import { countLabel } from '../page/library-model'
import { browserSettings, changedSettings, generalSettings } from './browser-settings'

interface MineItem {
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
}

interface MineProps {
  host: Host
  nav: ReactNode
  onOpenEntry: (collection: 'agents' | 'skills', key: string) => void
}

function missingFunction(error: unknown) {
  const code = errorCode(error)?.toLowerCase()
  return (
    code === 'function_not_found' ||
    code === 'not_found' ||
    /function_not_found|function (?:directory::mine::list )?not (?:found|registered)/i.test(errorMessage(error))
  )
}

export function MineView({ host, nav, onOpenEntry }: MineProps) {
  const [result, setResult] = useState<MineListing | 'older' | 'failed' | null>(null)
  const [attempt, setAttempt] = useState(0)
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
      <div className="dir-ui-kit-scroll">
        <p className="dir-ui-kit-lede">What in this iii is yours: it isn't part of a project or of this machine.</p>
        {result === null ? (
          <Loading label="Loading your setup" />
        ) : result === 'older' ? (
          <StatusPanel variant="info" headline="This needs a newer iii-directory." />
        ) : result === 'failed' ? (
          <StatusPanel variant="alert" headline="Couldn’t load your setup." action={retry} />
        ) : (
          <SetupList listing={result} host={host} onOpenEntry={onOpenEntry} retry={retry} />
        )}
      </div>
    </section>
  )
}

function SetupList({
  listing: { items, unread },
  host,
  onOpenEntry,
  retry,
}: Omit<MineProps, 'nav'> & { listing: MineListing; retry: ReactNode }) {
  const [browser, setBrowser] = useState(changedSettings)
  useEffect(() => {
    // Returning from Settings in this tab, or a change made in another tab.
    const refresh = () => setBrowser(changedSettings())
    const onStorage = ({ key }: StorageEvent) => {
      if (key === null || browserSettings.some((setting) => setting.key === key)) refresh()
    }
    window.addEventListener('hashchange', refresh)
    window.addEventListener('storage', onStorage)
    return () => {
      window.removeEventListener('hashchange', refresh)
      window.removeEventListener('storage', onStorage)
    }
  }, [])

  const memories = items.find((item) => item.kind === 'memories')
  const rows = (kind: MineItem['kind']) =>
    items
      .filter((item) => item.kind === kind)
      .map((item) => (
        <ItemRow
          key={`${item.entry ?? item.worker}:${item.name}`}
          item={item}
          bank={memories?.name}
          host={host}
          onOpenEntry={onOpenEntry}
        />
      ))

  // A rule lookup and a settings lookup can both miss the same worker.
  const notices = new Map<string, 'failed' | 'not_installed'>()
  for (const { worker, reason } of unread) {
    if (reason === 'failed') notices.set(worker, reason)
    else if ((worker === 'memory' || worker === 'secrets') && !notices.has(worker)) notices.set(worker, reason)
  }
  const empty = !items.length && !notices.size && !browser.length

  return (
    <>
      {empty ? (
        <EmptyState
          compact
          title="Nothing saved yet"
          description="Your instructions, memories and other choices will appear here."
        />
      ) : null}
      <Group title="Instructions" rows={rows('instruction')} />
      <Group
        title="Learned from your chats"
        note="iii wrote these by itself from what you said. Read them now and then."
        rows={rows('learned_instructions')}
      />
      <Group title="Memories" count={memories?.count} rows={rows('memories')} />
      <Group title="Skills" rows={rows('skill')} />
      <Group title="Agents" rows={rows('agent')} />
      <Group title="Settings" rows={rows('setting')} />
      <Group
        title="Settings of this browser"
        rows={browser.map(({ key, name }) => (
          <SetupRow key={key} title={name} open={generalSettings.has(key) ? openGeneralSettings : undefined} />
        ))}
      />
      <Group title="Secrets" note="Only the names. The values stay in the vault." rows={rows('secret')} />
      {Array.from(notices, ([worker, reason]) => (
        <div key={worker} className="dir-ui-kit-fine" role="status">
          {reason === 'failed' ? (
            <>
              {worker} didn't answer, so what it keeps isn't on this list. {retry}
            </>
          ) : (
            <>{worker} isn't installed.</>
          )}
        </div>
      ))}
    </>
  )
}

function openGeneralSettings() {
  window.location.hash = '#/configuration'
}

function ItemRow({
  item: { kind, name, worker, entry = worker, description, count },
  bank,
  host: { panels },
  onOpenEntry,
}: Omit<MineProps, 'nav'> & { item: MineItem; bank?: string }) {
  switch (kind) {
    case 'agent':
    case 'skill':
      return <SetupRow title={name} open={() => onOpenEntry(kind === 'agent' ? 'agents' : 'skills', name)} />
    case 'setting': {
      const path = [entry, ...name.split('.')].map(encodeURIComponent).join('/')
      return (
        <SetupRow
          title={description || name}
          detail={description ? `${worker}.${name}` : worker}
          open={() => {
            window.location.hash = `#/configuration/workers/${path}`
          }}
        />
      )
    }
    case 'secret':
      // The Secrets configuration edits vault paths, not individual secrets.
      return <Row title={name} mono />
    case 'instruction':
    case 'learned_instructions':
      return (
        <SetupRow
          title={name}
          open={panels && (() => panels.open({ pageId: 'memory', context: bank ? { type: 'bank', bank } : {} }))}
        />
      )
    case 'memories':
      return (
        <SetupRow
          title={
            count == null
              ? name
              : `${countLabel(count, { one: 'memory', other: 'memories' })} about you and how you work`
          }
          detail={count == null ? undefined : name}
          open={panels && (() => panels.open({ pageId: 'memory', context: { type: 'memory', bank: name } }))}
        />
      )
  }
}

function Group({
  title,
  rows,
  count = rows.length,
  note,
}: {
  title: string
  rows: ReactNode[]
  count?: number
  note?: string
}) {
  if (!rows.length) return null
  return (
    <section aria-label={title}>
      <Eyebrow as="h2">
        {title} ({count})
      </Eyebrow>
      {note ? <p className="dir-ui-kit-lede">{note}</p> : null}
      <List>{rows}</List>
    </section>
  )
}

function SetupRow({ title, detail, open }: { title: string; detail?: string; open?: () => void }) {
  if (!open) return <Row title={title} description={detail} />
  return (
    <ListItem className="dir-result" onClick={open} trailing={<ChevronRight aria-hidden />}>
      <span className="dir-result-body">
        <span>{title}</span>
        {detail ? <span className="dir-ui-kit-fine">{detail}</span> : null}
      </span>
    </ListItem>
  )
}
