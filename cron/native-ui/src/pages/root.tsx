/** The app's first page: the departures (C1) on a narrow window, the tracks (C6) on a wide one. */

import {
  Button,
  Column,
  createSignal,
  IconButton,
  iii,
  type JSX,
  type NodeRef,
  Page,
  Segmented,
  Show,
  TextField,
} from '@iii-dev/native-ui'
import type { Schedule } from '../model/api'
import { count, MONTH_NAMES, parts, WEEKDAY_NAMES } from '../model/time'
import { ZOOMS, type Zoom } from '../model/tracks'
import { doesOf, nameOf, ownerOf } from '../model/words'
import { clock, listing, load, now, restore, useCron } from '../store'
import { isWide, StoreNotice, zoneLine } from '../ui'
import { Axis, setZoom, zoom } from './axis'
import { Board } from './board'

export function RootPage() {
  useCron()
  void restore()
  const [searching, setSearching] = createSignal(false)
  const [query, setQuery] = createSignal('')
  let menuButton: NodeRef | undefined

  const words = () => (searching() ? query().trim().toLowerCase().split(/\s+/).filter(Boolean) : [])
  const matches = (s: Schedule) => {
    const all = words()
    if (!all.length) return true
    const text = [nameOf(s), doesOf(s), ownerOf(s), s.expression].join(' ').toLowerCase()
    return all.every((w) => text.includes(w))
  }
  const subtitle = () => {
    const l = listing()
    if (!l) return null
    const many = count(l.schedules.length, 'schedule')
    if (!isWide()) return `${many} · ${zoneLine(l.clock)}`
    const p = parts(clock(), now())
    return `${WEEKDAY_NAMES[p.weekday]} ${p.day} ${MONTH_NAMES[p.month - 1]} · ${many} · ${zoneLine(l.clock)}`
  }
  const toggleSearch = () => {
    setSearching((on) => !on)
    setQuery('')
  }

  const menu = async () => {
    const items: [string, string, () => unknown][] = [
      ['The week by hour', 'calendar', () => iii.nav.push('week')],
      ['Refresh', 'refresh-cw', () => load()],
    ]
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[choice]?.[2]()
  }

  const actions = (): JSX.Element => [
    <Show when={isWide()}>
      <Segmented
        testTag="zoom"
        compact
        options={[...ZOOMS]}
        selected={zoom()}
        onSelect={(i: number) => setZoom(i as Zoom)}
      />
    </Show>,
    <IconButton
      testTag="search"
      icon="search"
      label="Search"
      active={searching()}
      enabled={!!listing()}
      onPress={toggleSearch}
    />,
    <Show
      when={isWide()}
      fallback={<IconButton testTag="new" icon="plus" label="New schedule" onPress={() => void iii.nav.push('new')} />}
    >
      <Button testTag="new" kind="outline" small icon="plus" onPress={() => void iii.nav.push('new')}>
        New schedule
      </Button>
    </Show>,
    <IconButton
      testTag="menu"
      ref={(node) => {
        menuButton = node
      }}
      icon="ellipsis-vertical"
      label="More"
      onPress={() => void menu()}
    />,
  ]

  return (
    <Page
      testTag="cron"
      title="Cron"
      subtitle={subtitle()}
      actions={actions()}
      top={
        <Column>
          <StoreNotice />
          <Show when={searching()}>
            <TextField
              testTag="query"
              padding={[8, 16]}
              value={query()}
              onChange={setQuery}
              placeholder="A name, a function or a worker"
              leadingIcon="search"
              keyboard="search"
              clearable
              autofocus
            />
          </Show>
        </Column>
      }
    >
      <Show when={isWide()} fallback={<Board matches={matches} searching={words().length > 0} />}>
        <Axis matches={matches} searching={words().length > 0} />
      </Show>
    </Page>
  )
}
