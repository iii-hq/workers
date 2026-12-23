/** Words on any screen, on a phone: the screens that have them, two in a row. */

import {
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  iii,
  ListRow,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { open } from '../actions'
import { useFind } from '../find'
import type { FoundBoard } from '../model/api'
import { type Picture, thumb } from '../model/library'
import { canvases, screens } from '../model/words'
import { canvas, keep, kept } from '../store'
import { Shot } from '../ui'

const RECENT = 'words'
const MOST_RECENT = 8
/** Words that stood for as long as this were looked for, not on the way to others. */
const STOOD = 1500
/** Times its width: a longer screen is cut at its bottom. */
const TALLEST = 1.7

interface Hit extends FoundBoard {
  canvas: string
  of: string
}

export function SearchPage() {
  const page = usePage()
  const [text, setText] = createSignal('')
  const finding = useFind(text)
  const [recent, setRecent] = createSignal<readonly string[]>([])
  void kept(RECENT).then((words) => {
    if (Array.isArray(words)) setRecent(words.filter((w): w is string => typeof w === 'string').slice(0, MOST_RECENT))
  })
  const remember = (words: string) => {
    const all = [words, ...recent().filter((w) => w !== words)].slice(0, MOST_RECENT)
    setRecent(all)
    keep(RECENT, all)
  }
  createEffect(() => {
    const words = finding.asked()
    if (!words || !finding.found()?.canvases.length) return
    const timer = setTimeout(() => remember(words), STOOD)
    onCleanup(() => clearTimeout(timer))
  })
  const hits = createMemo(() =>
    (finding.found()?.canvases ?? []).flatMap((c) =>
      c.boards.map((b): Hit => ({ ...b, canvas: c.id, of: c.archived ? `${c.title}, put away` : c.title })),
    ),
  )
  const width = () => Math.floor(((iii.env.width || 390) - 32 - 14) / 2)
  const go = (hit: Hit) => {
    remember(finding.asked())
    open(hit.canvas, { board: hit.board })
  }
  return (
    <Page topBar={false}>
      <Row gap={6} padding={[8, 16, 8, 6]}>
        <IconButton testTag="back" icon="chevron-left" label="Back" tone="default" onPress={() => page.pop()} />
        <TextField
          testTag="find"
          weight={1}
          value={text()}
          placeholder="Words on any screen"
          leadingIcon="search"
          keyboard="search"
          imeAction="search"
          clearable
          autofocus
          onChange={setText}
        />
      </Row>
      <Divider />
      <Scroll testTag="hits" weight={1}>
        <Show when={!text().trim()}>
          <For each={recent()}>
            {(words) => (
              <ListRow testTag={`recent-${words}`} icon="history" title={words} onPress={() => setText(words)} />
            )}
          </For>
          <Show when={!recent().length}>
            <Text role="small" tone="muted" padding={[8, 16]} testTag="hint">
              What is written on a screen: a button, a price, a name.
            </Text>
          </Show>
        </Show>
        <Show when={finding.error()}>
          <Text testTag="error" tone="danger" padding={[8, 16]}>
            {finding.error()}
          </Text>
        </Show>
        <Show when={finding.busy() && !finding.found()}>
          <Spinner alignSelf="center" padding={24} />
        </Show>
        <Show when={finding.found()}>
          {(found) => (
            <Show
              when={hits().length}
              fallback={
                <EmptyState
                  testTag="none"
                  icon="search"
                  title={`No screen says “${finding.asked()}”`}
                  description="It looks for words as they stand on the screens. Capitals and accents don’t matter."
                />
              }
            >
              <Row padding={[10, 16, 12, 16]} align="end">
                <Text testTag="found" role="heading" weight={1}>
                  {`${found().more ? 'More than ' : ''}${screens(found().count)}`}
                </Text>
                <Text role="small" tone="muted">
                  {`in ${canvases(found().canvases.length)}`}
                </Text>
              </Row>
              <Row gap={14} align="start" padding={[0, 16, 24, 16]}>
                <For each={[0, 1]}>
                  {(side) => (
                    <Column gap={18} width={width()}>
                      <For each={hits().filter((_, i) => i % 2 === side)}>
                        {(hit) => <HitCard hit={hit} width={width()} onPress={() => go(hit)} />}
                      </For>
                    </Column>
                  )}
                </For>
              </Row>
            </Show>
          )}
        </Show>
      </Scroll>
    </Page>
  )
}

function HitCard(props: { hit: Hit; width: number; onPress: () => void }) {
  /** The library knows the size of a canvas's first screens; another has a phone's until its picture is there. */
  const picture = (): Picture => {
    const known = canvas(props.hit.canvas)?.boards.find((b) => b.id === props.hit.board)
    const h = Math.round((props.width * (known?.h ?? 844)) / (known?.w ?? 390))
    return thumb({ ...props.hit, id: props.hit.board }, props.width, Math.min(h, Math.round(props.width * TALLEST)))
  }
  return (
    <Column gap={8} testTag={`hit-${props.hit.canvas}-${props.hit.board}`}>
      <Shot
        picture={picture()}
        radius={10}
        label={`${props.hit.title}, ${props.hit.of}`}
        onPress={() => props.onPress()}
      />
      <Column>
        <Text role="strong" maxLines={1} onPress={() => props.onPress()}>
          {props.hit.title}
        </Text>
        <Text role="small" tone="muted" maxLines={1}>
          {props.hit.of}
        </Text>
      </Column>
    </Column>
  )
}
