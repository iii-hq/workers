/** What the app opens on: the pinned keys as controls, and how much is being written. */

import {
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  For,
  iii,
  ListRow,
  Row,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { PinCard } from './cards'
import { pins, pinsReady } from './device'
import { draftList } from './editor'
import { rateText } from './feed'
import { beat, feed, live, pages } from './live'
import type { Pin } from './pins'
import { Heading } from './ui'

const idOf = (pin: Pin) => JSON.stringify([pin.scope, pin.key])

export function Overview() {
  /** The cards that need the whole line, by key: known once their value came. */
  const [wide, setWide] = createSignal<ReadonlySet<string>>(new Set())
  // Figures go two by two. A row that stays the same stays the same object, so its cards are not made again.
  const rows = createMemo<Pin[][]>((before) => {
    const out: Pin[][] = []
    for (const pin of pins()) {
      const last = out[out.length - 1]
      if (last?.length === 1 && !wide().has(idOf(pin)) && !wide().has(idOf(last[0]))) last.push(pin)
      else out.push([pin])
    }
    return out.map((row) => before.find((old) => old.length === row.length && old.every((p, i) => p === row[i])) ?? row)
  }, [])
  const open = (pin: Pin) => () => void iii.nav.push('key', { scope: pin.scope, key: pin.key })
  return (
    <Column gap={20} padding={16}>
      <For each={draftList()}>
        {(draft) => (
          <Card tone="attention" onPress={() => void iii.nav.push('key', { scope: draft.scope, key: draft.key })}>
            <Text testTag="unsaved" role="strong" maxLines={1} overflow="middle">
              {`Changes to ${draft.key} are not saved`}
            </Text>
            <Text role="small" tone="secondary">
              {draft.scope}
            </Text>
          </Card>
        )}
      </For>
      <Column gap={12}>
        <Heading title="PINNED">
          <Show when={pins().length}>
            <Button testTag="pins-edit" small kind="ghost" onPress={() => void iii.nav.push('pins')}>
              Edit
            </Button>
          </Show>
        </Heading>
        <For
          each={rows()}
          fallback={
            <Show when={pinsReady()}>
              <Text testTag="pins-none" role="small" tone="secondary">
                Pin a key to see it here as it changes, and to change it in place: a flag, a counter, a status.
              </Text>
            </Show>
          }
        >
          {(row) => (
            <Row gap={12} align="stretch">
              <For each={row}>
                {(pin) => (
                  <PinCard
                    pin={pin}
                    channel={pages}
                    open={open(pin)}
                    wide={(is) => {
                      if (wide().has(idOf(pin)) === is) return
                      const next = new Set(wide())
                      if (is) next.add(idOf(pin))
                      else next.delete(idOf(pin))
                      setWide(next)
                    }}
                  />
                )}
              </For>
            </Row>
          )}
        </For>
      </Column>
      <Activity />
    </Column>
  )
}

/** Writes by second, and the way to the feed. Before the first change it has no number to give. */
export function Activity() {
  const minute = createMemo(() => {
    beat()
    return feed.minute()
  })
  const rate = createMemo(() => {
    beat()
    const { value, unit } = rateText(feed.rate(Date.now()))
    return `${value} ${unit}`
  })
  return (
    <Show
      when={minute()}
      fallback={
        <Column>
          <ListRow
            testTag="activity"
            icon="activity"
            title="Live"
            subtitle={live() ? 'Every write, as it happens' : 'Not listening right now'}
            chevron
            onPress={() => void iii.nav.push('live')}
          />
        </Column>
      }
    >
      {(now) => (
        <Card testTag="activity" gap={12} onPress={() => void iii.nav.push('live')}>
          <Row align="center" justify="spaceBetween" gap={12}>
            <Text testTag="rate" role="strong">
              {rate()}
            </Text>
            <Text role="small" tone="secondary">
              Open the live feed
            </Text>
          </Row>
          <Chart
            testTag="activity-chart"
            kind="bar"
            height={48}
            series={[now().updated.map((n, i) => n + now().created[i] + now().deleted[i])]}
            tones={['muted']}
            live={{ at: now().at, every: 1000 }}
          />
        </Card>
      )}
    </Show>
  )
}
