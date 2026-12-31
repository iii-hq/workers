/**
 * A new tab before it is one (Phone-New): where to go, by an address, by
 * words to search for, or back to where the open tabs were. Nothing opens in
 * the worker, and nothing of what is typed leaves the device, before the
 * person goes.
 */

import {
  Column,
  createMemo,
  createSignal,
  For,
  IconButton,
  iii,
  ListRow,
  onMount,
  Page,
  Row,
  Show,
  Spacer,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { displayUrl, isBlank, tabTitle, typedAs, webUrl } from '../address'
import { browser, type Visit } from '../api'
import { desk, draft, openAt, sessions, setDraft, since, starting } from '../state'
import { goes } from './bars'

/** Tabs whose visits are read, those used last first, and the places shown: as many as fit over a keyboard. */
const TABS = 4
const PLACES = 4

interface Place {
  title: string
  url: string
}

/** Where the open tabs were, the last place first, each address once. */
export function placesOf(visits: readonly Visit[]): Place[] {
  const seen = new Set<string>()
  const places: Place[] = []
  for (const v of [...visits].sort((a, b) => (b?.timestamp ?? 0) - (a?.timestamp ?? 0))) {
    const url = webUrl(v?.url)
    if (!url || seen.has(url)) continue
    seen.add(url)
    places.push({ url, title: tabTitle(v.title, url) })
  }
  return places
}

/** The places with every word of `text` in their name or address. */
export function matching(places: readonly Place[], text: string): Place[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean)
  return places.filter((p) => {
    const all = `${p.title} ${p.url}`.toLowerCase()
    return words.every((w) => all.includes(w))
  })
}

export function NewTab() {
  const [text, setText] = createSignal('')
  const [places, setPlaces] = createSignal<readonly Place[]>([])
  const online = () => iii.env.online
  const incognito = () => draft()?.incognito === true

  onMount(() => {
    // Incognito tabs leave no trace, here neither.
    const from = sessions()
      .filter((s) => !s.incognito && !isBlank(s.url))
      .sort((a, b) => (b.last_used_ms ?? 0) - (a.last_used_ms ?? 0))
      .slice(0, TABS)
    void Promise.all(from.map((s) => browser.visits(s.session_id, '').catch(() => []))).then((all) =>
      setPlaces(placesOf(all.flat())),
    )
  })

  const shown = createMemo(() => matching(places(), text().trim()).slice(0, PLACES))
  const typed = createMemo(() => typedAs(text()))
  const open = (url: string) => void openAt(url)
  const go = (value: string) => goes(value, open)

  const Places = () => (
    <Show when={shown().length > 0}>
      <Text testTag="places-label" role="small" tone="muted" padding={[12, 16, 4, 16]} text="Where you were" />
      <For each={shown()}>
        {(place) => (
          <ListRow
            testTag="place"
            title={place.title}
            subtitle={displayUrl(place.url)}
            subtitleMono
            icon="globe"
            enabled={online() && !starting()}
            onPress={() => open(place.url)}
          />
        )}
      </For>
    </Show>
  )
  const Go = () => (
    <Show when={typed()}>
      {(t: () => NonNullable<ReturnType<typeof typed>>) => (
        <Show when={t().kind !== 'refused'}>
          <ListRow
            testTag="go"
            title={t().kind === 'search' ? 'Search the web' : 'Go to this address'}
            subtitle={text().trim()}
            icon={t().kind === 'search' ? 'search' : 'arrow-right'}
            enabled={online() && !starting()}
            onPress={() => go(text())}
          />
        </Show>
      )}
    </Show>
  )
  const ProfileName = () => (
    <Show when={!incognito() && draft()?.profile}>
      <Text testTag="new-tab-profile" role="small" tone="muted" padding={[0, 16]} text={draft()?.profile?.name} />
    </Show>
  )
  const Bar = () => (
    <Row testTag="new-tab-bar" gap={4} padding={[8, 8]}>
      <IconButton
        testTag="incognito"
        icon="eye-off"
        size={44}
        active={incognito()}
        label={incognito() ? 'Incognito, on' : 'Incognito, off'}
        onPress={() => setDraft({ ...draft(), incognito: !incognito() })}
      />
      <TextField
        testTag="new-tab-field"
        weight={1}
        value={text()}
        onChange={setText}
        onSubmit={go}
        placeholder={incognito() ? 'Incognito: nothing is kept' : 'Address or search'}
        keyboard="search"
        imeAction="go"
        autocorrect={false}
        autofocus
      />
      <Show when={!starting()} fallback={<Spinner testTag="starting" size={20} padding={12} />}>
        <IconButton testTag="new-tab-cancel" icon="x" label="Cancel" size={44} onPress={() => setDraft(null)} />
      </Show>
    </Row>
  )

  // The field is where the bar of a page is: over it on a computer, else near the thumb. What it finds is next to it.
  const body = (
    <Column testTag="new-tab-screen" weight={1}>
      {desk() ? [<Bar />, <ProfileName />, <Go />, <Places />] : null}
      <Spacer weight={1} />
      {desk() ? null : [<Places />, <Go />, <ProfileName />, <Bar />]}
    </Column>
  )
  return since(8) ? (
    body
  ) : (
    <Page testTag="new-tab-page" title="New tab">
      {body}
    </Page>
  )
}
