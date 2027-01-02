import { EmptyState, Eyebrow, List, ListItem } from '@iii-dev/console-ui'
import { ChevronRight } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { Row } from '../lib/widgets'
import { countLabel } from '../page/library-model'
import { browserSettings, changedSettings, generalSettings } from './browser-settings'
import type { MineItem, MineListing, MineProps } from './MineView'
import { groupTitles } from './setup'

export function SetupList({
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
      <Group title={groupTitles.instruction} rows={rows('instruction')} />
      <Group
        title={groupTitles.learned_instructions}
        note="iii wrote these by itself from what you said. Read them now and then."
        rows={rows('learned_instructions')}
      />
      <Group title={groupTitles.memories} count={memories?.count} rows={rows('memories')} />
      <Group title={groupTitles.skill} rows={rows('skill')} />
      <Group title={groupTitles.agent} rows={rows('agent')} />
      <Group title={groupTitles.setting} rows={rows('setting')} />
      <Group
        title={groupTitles.browser_setting}
        rows={browser.map(({ key, name }) => (
          <SetupRow key={key} title={name} open={generalSettings.has(key) ? openGeneralSettings : undefined} />
        ))}
      />
      <Group title={groupTitles.secret} note="Only the names. The values stay in the vault." rows={rows('secret')} />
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
