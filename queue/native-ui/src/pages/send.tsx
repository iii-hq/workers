/** One message by hand: which topic, then what is in it. */

import {
  Column,
  createSignal,
  Divider,
  EmptyState,
  For,
  type JsonObject,
  ListRow,
  Page,
  Scroll,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { SendByHand } from '../by-hand'
import { moveText } from '../model/pace'
import { listText } from '../model/time'
import { hueOfQueue, now, overview, queues } from '../store'
import { Inset, Section, Stale, Waiting } from '../ui'

export function SendPage(props: { params: JsonObject }) {
  const [topic, setTopic] = createSignal(typeof props.params.topic === 'string' ? props.params.topic : null)
  const [typed, setTyped] = createSignal('')
  const topics = () => queues().filter((q) => !q.rules && !q.unheard)
  const named = () => queues().filter((q) => q.rules)
  const go = () => typed().trim() && setTopic(typed().trim())
  return (
    <Page title="Send one by hand" subtitle={topic() ?? undefined}>
      <Show when={overview()} fallback={<Waiting />}>
        <Scroll testTag="send" gap={20} padding={[16, 0, 32, 0]}>
          <Stale inset />
          <Show
            when={topic()}
            fallback={
              <>
                <Section title="TO WHICH TOPIC" testTag="topics" rows>
                  <Column>
                    <For each={topics()}>
                      {(q) => (
                        <>
                          <ListRow
                            testTag={`topic-${q.name}`}
                            hue={hueOfQueue(q.name)}
                            title={q.name}
                            subtitle={q.waiting === null ? undefined : moveText(q, now())}
                            chevron
                            onPress={() => setTopic(q.name)}
                          />
                          <Divider />
                        </>
                      )}
                    </For>
                  </Column>
                  <Show when={!topics().length}>
                    <EmptyState
                      testTag="no-topics"
                      icon="send"
                      title="No topic is known here"
                      description="Write its name: whoever listens to it gets the message."
                    />
                  </Show>
                </Section>
                <Inset gap={20}>
                  <TextField
                    testTag="topic-name"
                    label="Another topic"
                    placeholder="orders.created"
                    autocorrect={false}
                    mono
                    imeAction="next"
                    value={typed()}
                    onChange={setTyped}
                    onSubmit={go}
                  />
                  <Text role="small" tone="muted" visible={named().length > 0} testTag="not-named">
                    {`${listText(named().map((q) => q.name))} ${named().length === 1 ? 'takes' : 'take'} messages from code only: a worker calls a function through ${named().length === 1 ? 'it' : 'them'}.`}
                  </Text>
                </Inset>
              </>
            }
          >
            {(name) => <SendByHand topic={name()} />}
          </Show>
        </Scroll>
      </Show>
    </Page>
  )
}
