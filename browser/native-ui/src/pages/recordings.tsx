/**
 * What was recorded, of every tab or of one: whose each is, how long, and
 * the way to it. The one being made is there too.
 */

import {
  type Bound,
  Button,
  Column,
  createEffect,
  createList,
  createSignal,
  EmptyState,
  type HostFile,
  Image,
  type JsonObject,
  List,
  ListRow,
  Page,
  Segmented,
  Show,
  Spinner,
  StatusDot,
  StatusPanel,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Recording } from '../api'
import { clock, long, size } from '../format'
import { nameOf, readRecordings, recordings, recordingsError, show, whoOf } from '../recordings'
import { sessionOf, since } from '../state'

interface FilmRow {
  key: string
  /** 0: with its still, 1: without one, 2: being made. */
  kind: 0 | 1 | 2
  title: string
  subtitle: string
  at: number
  /** The same for an iii app that writes no moments. */
  time: string
  still: JsonObject
}

/** Its first picture. No key: it shows what the person sees signed in, and nothing of that stays on the device. */
const stillOf = (r: Recording): HostFile & JsonObject => ({
  fn: 'browser::recording::read',
  payload: { recording_id: r.id, poster: true },
})

const rowOf = (r: Recording, still: boolean): FilmRow => {
  const profile = r.profile && sessionOf(r.tab)?.profile
  const title = nameOf(r)
  const who = whoOf(r)
  const made = who && `by ${who}`
  const says =
    r.state === 'recording'
      ? ['Recording now', made]
      : r.missing
        ? ['Its video is gone', made]
        : r.state === 'unfinished'
          ? ['Not a video yet', made]
          : [long(r.ms), size(r.bytes), made]
  return {
    key: r.id,
    kind: r.state === 'recording' ? 2 : r.poster && still ? 0 : 1,
    title: profile && profile.id === r.profile && profile.name ? `${title} · ${profile.name}` : title,
    subtitle: says.filter(Boolean).join(' · '),
    at: r.started,
    time: clock(r.started),
    still: stillOf(r),
  }
}

export function RecordingsPage(props: { params: JsonObject }) {
  const session = typeof props.params.session === 'string' ? props.params.session : null
  const [every, setEvery] = createSignal(session === null)
  /** The iii app fetches a picture itself. */
  const still = since(6)
  const rows = createList<FilmRow>({ key: 'key', kind: 'kind' })
  const those = () => (recordings() ?? []).filter((r) => every() || r.tab === session)
  createEffect(() => rows.set(those().map((r) => rowOf(r, still))))

  const sum = () => {
    const all = those()
    if (!all.length) return null
    const bytes = all.reduce((n, r) => n + r.bytes, 0)
    return `${all.length === 1 ? '1 recording' : `${all.length} recordings`}${bytes ? `, ${size(bytes)}` : ''}`
  }
  const open = (row: FilmRow) => void show(row.key)
  const when = (row: Bound<FilmRow>) =>
    since(3) ? (
      <Timestamp at={row.at} style="short" role="small" tone="muted" />
    ) : (
      <Text role="small" tone="muted" text={row.time} />
    )

  return (
    <Page
      testTag="recordings-page"
      title="Recordings"
      subtitle={sum()}
      top={
        <Column gap={8} padding={session || recordingsError() ? [8, 12] : 0}>
          <Show when={session}>
            <Segmented
              testTag="recordings-which"
              options={['This tab', 'All']}
              selected={every() ? 1 : 0}
              onSelect={(i: number) => setEvery(i === 1)}
            />
          </Show>
          <Show when={recordingsError()}>
            {(words: () => string) => (
              <StatusPanel
                testTag="recordings-error"
                variant="alert"
                headline="Couldn't read the recordings"
                detail={words()}
                action={
                  <Button testTag="recordings-retry" small onPress={() => void readRecordings()}>
                    Retry
                  </Button>
                }
              />
            )}
          </Show>
        </Column>
      }
    >
      <List
        testTag="recordings-list"
        weight={1}
        source={rows}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              leading={still && <Image width={40} height={40} fit="cover" radius={6} file={row.still} />}
              trailing={when(row)}
              onPress={open}
            />
          ),
          (row) => (
            <ListRow title={row.title} subtitle={row.subtitle} icon="film" trailing={when(row)} onPress={open} />
          ),
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              leading={<StatusDot tone="alert" />}
              trailing={when(row)}
              onPress={open}
            />
          ),
        ]}
        empty={
          <Show when={recordings()} fallback={<Spinner padding={24} />}>
            <EmptyState
              testTag="recordings-empty"
              icon="film"
              title={every() ? 'No recordings yet' : 'No recordings of this tab'}
              description="Record a page from its three dots. An agent can record too."
            />
          </Show>
        }
      />
    </Page>
  )
}
