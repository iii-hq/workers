/** One request, from start to end: a page on a phone, and as wide as there is room elsewhere. */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  Divider,
  type Hue,
  IconButton,
  iii,
  type JsonObject,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { handKey, handOver, isBusy } from '../actions'
import { type Env, type Group, num } from '../model/api'
import { isFar, seconds } from '../model/logs'
import { type Request, requestSays, requestTitle } from '../model/logs-request'
import { MINUTE, many, SECOND, why } from '../model/words'
import { groupsAsk, now, useRead, useWorld } from '../store'
import { Gate } from '../ui/gate'
import { copy, huesIn } from '../ui/logplace'
import { Rails, RequestState, requestAsk, type Traced } from '../ui/logrequest'
import { Silence } from '../ui/parts'

export function RequestPage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const trace = String(props.params.trace ?? '')
  const at = num(props.params.at) ?? now()
  const world = useWorld(() => [id])
  const env = createMemo(() => world.env(id))
  const traced = useRead<Traced>(() => {
    const e = env()
    return e ? requestAsk(e, trace, at) : null
  })
  const groups = useRead<readonly Group[]>(() => {
    const e = env()
    return e ? groupsAsk(e) : null
  })
  const hueOf = (who: string): Hue => huesIn(groups().value ?? [])(who)
  const r = () => traced().value?.request
  const first = () => r()?.steps[0].line.at ?? at
  let anchor: NodeRef | undefined
  return (
    <Page
      testTag="request"
      title="One request"
      subtitle={env() ? `${env()?.project} ${env()?.name}` : null}
      top={<Silence world={world} />}
      actions={<IconButton testTag="copy-id" icon="copy" label="Copy its id" onPress={() => void copy(trace)} />}
    >
      <Gate world={world}>
        <Column weight={1}>
          <Scroll weight={1} padding={16} gap={12}>
            <RequestState traced={traced} why={why(traced().error)} />
            <Show when={r()}>
              {(q: Accessor<Request>) => (
                <>
                  <Text role="title" testTag="request-title">
                    {requestTitle(q())}
                  </Text>
                  <Row gap={6} align="center" wrap>
                    <Timestamp
                      at={first()}
                      style={isFar(first(), now()) ? 'dateTime' : 'time'}
                      role="codeSmall"
                      tone="muted"
                    />
                    <Text role="codeSmall" tone="muted" maxLines={1} testTag="request-facts">
                      {[
                        seconds(first()),
                        trace.slice(0, 8),
                        many(q().steps.length, 'line'),
                        q().errors ? many(q().errors, 'error') : null,
                      ]
                        .filter((x) => x)
                        .join(' · ')}
                    </Text>
                  </Row>
                  <Text role="small" tone="warning" visible={!!traced().value?.cut} testTag="request-cut">
                    It wrote more than this: only its last lines are here.
                  </Text>
                  <Rails
                    request={q()}
                    hueOf={hueOf}
                    onLine={(l) => void copy(l.body ? `${l.text}\n${l.body}` : l.text)}
                  />
                </>
              )}
            </Show>
          </Scroll>
          <Divider />
          <Row gap={8} padding={[12, 16]}>
            <Button
              testTag="around-it"
              kind="outline"
              weight={1}
              onPress={() =>
                void iii.nav.push('logs', { id, from: first() - 2 * SECOND, to: first() + 5 * MINUTE, view: 'lines' })
              }
            >
              Around it
            </Button>
            <Show when={world.canHand() && r() && env()}>
              {(e: Accessor<Env>) => (
                <Button
                  ref={(node) => (anchor = node)}
                  testTag="hand-request"
                  kind="primary"
                  icon="bot"
                  weight={1}
                  loading={isBusy(handKey(e()))}
                  onPress={() => {
                    const q = r() as Request
                    void handOver(
                      e(),
                      {
                        from: first() - MINUTE,
                        to: first() + q.total + MINUTE,
                        says: requestSays(q, trace),
                        deployment: q.steps[0].line.deployment,
                        worker: null,
                      },
                      anchor ?? null,
                    )
                  }}
                >
                  Ask an agent why
                </Button>
              )}
            </Show>
          </Row>
        </Column>
      </Gate>
    </Page>
  )
}
