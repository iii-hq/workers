/** Storage: what arrived last, or a cover for each bucket. */
import {
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  For,
  iii,
  Match,
  Page,
  Row,
  Show,
  Spinner,
} from '@iii-dev/native-ui'
import { Switch as Either } from 'solid-js'
import { missing } from '../api'
import { buckets, bucketsFailed, readBuckets, rememberBuckets, useWall } from '../latest'
import { problemOf } from '../problem'
import { Notice, Trouble } from '../ui'
import { CoversView } from './covers'
import { Bring, Switch } from './header'
import { WallView } from './wall'

/** What to ask an agent for when nothing was ever put here: the words are written in a new conversation, not sent. */
const ASKS: readonly { label: string; text: string }[] = [
  { label: 'A postcard', text: 'Make me a postcard of a place you like, as a picture, and keep it in Storage.' },
  { label: 'Tonight’s sky', text: 'Draw tonight’s sky, as a picture, and keep it in Storage.' },
  { label: 'My week as a PDF', text: 'Put my week on one page, as a PDF, and keep it in Storage.' },
]

/** The reading the page was left on, for as long as the VM lives: a new start opens on Latest. */
const [reading, setReading] = createSignal<'latest' | 'buckets'>('latest')

export function RootPage() {
  const wall = useWall()
  const faces = useWall({ per: 6 })
  void rememberBuckets()
  createEffect(() => {
    if (iii.env.visible && iii.env.online) void readBuckets()
  })
  const loading = () => wall.loading() || (buckets() === null && !bucketsFailed())
  const nobody = () => bucketsFailed()
  const slow = createMemo(() => wall.buckets().filter((b) => b.state === 'reading' && b.all === false))
  const failedAll = () => wall.buckets().length > 0 && wall.buckets().every((b) => b.state === 'failed')
  const showsBuckets = () => reading() === 'buckets' || wall.older() || failedAll()
  const again = () => {
    void readBuckets()
    void wall.again()
    void faces.again()
  }
  const keep = () => void iii.nav.push('editor', { name: 'files', local: true }).then(again)

  return (
    <Page
      title=""
      testTag="storage"
      shortcuts={[
        { id: 'latest', keys: 'l', label: 'Latest' },
        { id: 'buckets', keys: 'b', label: 'Buckets' },
      ]}
      onShortcut={(id: string) => setReading(id === 'buckets' ? 'buckets' : 'latest')}
      leading={
        <Switch
          second={showsBuckets()}
          shown={!wall.older() && (buckets()?.length ?? 0) > 0}
          onSelect={(second) => setReading(second ? 'buckets' : 'latest')}
        />
      }
      actions={
        <Show when={(buckets()?.length ?? 0) > 0}>
          <Bring />
        </Show>
      }
    >
      <Column weight={1}>
        <Show when={wall.older() && !nobody()}>
          <Notice tag="older" text="Update Storage to see what arrived last." />
        </Show>
        <Show when={slow().length > 0 && !showsBuckets()}>
          <Notice
            tag="reading-still"
            text={`Still reading ${slow()
              .map((b) => b.bucket)
              .join(', ')}`}
          />
        </Show>
        <Either>
          <Match when={nobody()}>
            {(f) =>
              missing(f()) ? (
                <EmptyState
                  testTag="no-worker"
                  icon="hard-drive"
                  title="Storage isn’t running"
                  description="Its worker isn’t answering on this engine."
                />
              ) : (
                <Trouble
                  of={{ ...problemOf(f(), ''), title: 'Couldn’t list buckets', remedies: ['again'] }}
                  onDo={again}
                />
              )
            }
          </Match>
          <Match when={loading()}>
            <Column weight={1} align="center" justify="center">
              <Spinner testTag="loading" />
            </Column>
          </Match>
          <Match when={buckets()?.length === 0}>
            <EmptyState
              testTag="no-bucket"
              icon="hard-drive"
              title="Nothing here yet"
              description="Files your agents make land here."
              actions={
                <Row gap={8} wrap>
                  <Button testTag="keep" kind="primary" onPress={keep}>
                    Keep them on this engine
                  </Button>
                  <Button testTag="own" onPress={() => void iii.nav.push('editor', {}).then(again)}>
                    Use a bucket of yours
                  </Button>
                </Row>
              }
            />
          </Match>
          <Match when={showsBuckets()}>
            <CoversView files={faces.files()} known={faces.buckets()} onAgain={again} />
          </Match>
          <Match when={true}>
            <WallView
              wall={wall}
              above={slow().length ? 36 : 0}
              empty={
                <EmptyState
                  testTag="no-file"
                  icon="image"
                  title="Nothing here yet"
                  description="Files your agents make land here. Ask for one:"
                  actions={
                    <Row gap={8} wrap>
                      <For each={ASKS}>
                        {(ask, i) => (
                          <Button
                            testTag={`ask-${i()}`}
                            onPress={() => void iii.chat.start(ask.text).catch(iii.reportError)}
                          >
                            {ask.label}
                          </Button>
                        )}
                      </For>
                    </Row>
                  }
                />
              }
            />
          </Match>
        </Either>
      </Column>
    </Page>
  )
}
