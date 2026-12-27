/** What the app opens on: the pinned keys as controls, and how much is being written. */

import {
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  For,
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
import { go } from './nav'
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
  const open = (pin: Pin) => () => go('key', { scope: pin.scope, key: pin.key })
  return (
    <Column>
      <Column gap={20} padding={[16, 16, 20, 16]}>
        <For each={draftList()}>
          {(draft) => (
            <Card tone="attention" onPress={() => go('key', { scope: draft.scope, key: draft.key })}>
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
              <Button testTag="pins-edit" small kind="ghost" onPress={() => go('pins')}>
                Edit
              </Button>
            </Show>
          </Heading>
          <Column gap={8}>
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
                <Row gap={8} align="stretch">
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
                  {/* Alone on its line, a figure still takes half of it (board S1). */}
                  <Show when={row.length === 1 && !wide().has(idOf(row[0]))}>
                    <Column weight={1} />
                  </Show>
                </Row>
              )}
            </For>
          </Column>
        </Column>
      </Column>
      <Activity />
    </Column>
  )
}

/**
 * Writes by second, and the way to the feed. Before the first change it has no
 * number to give. Outside the page's padding: a row has its own, and its text
 * starts where the headings' do.
 */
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
        <Column padding={[0, 0, 8, 0]}>
          <ListRow
            testTag="activity"
            icon="activity"
            title="Live"
            subtitle={live() ? 'Every write, as it happens' : 'Not listening right now'}
            chevron
            padding={[0, 16]}
            onPress={() => go('live')}
          />
        </Column>
      }
    >
      {(now) => (
        <Column padding={[0, 16, 20, 16]}>
          <Card testTag="activity" gap={12} onPress={() => go('live')}>
            <Row align="center" justify="spaceBetween" gap={12}>
              <Text testTag="rate" role="strong" maxLines={1}>
                {rate()}
              </Text>
              <Text role="small" tone="secondary" weight={1} align="end" maxLines={1}>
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
        </Column>
      )}
    </Show>
  )
}
