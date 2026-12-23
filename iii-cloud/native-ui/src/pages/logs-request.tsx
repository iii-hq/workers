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
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import { type Env, type Group, num } from '../model/api'
import { isFar, seconds } from '../model/logs'
import { wholeLine } from '../model/logs-lines'
import { type Request, requestSays, requestTitle } from '../model/logs-request'
import { MINUTE, many, SECOND, why } from '../model/words'
import { groupsAsk, now, useRead, useWorld } from '../store'
import { Gate } from '../ui/gate'
import { HandButton } from '../ui/hand'
import { huesIn } from '../ui/logplace'
import { Near, Rails, RequestState, requestAsk, type Traced } from '../ui/logrequest'
import { Deed, Deeds, How, huesOf, room, Silence, share } from '../ui/parts'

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
  /** Away from a phone the two are as wide as their words. */
  const phone = () => room() === 'phone'
  const wide = () => room() === 'desk'
  const Story = () => (
    <Scroll weight={1} padding={wide() ? [20, 24] : 16} gap={12}>
      <Show when={env()}>
        {(e: Accessor<Env>) => (
          <How env={e()} hue={huesOf(world.projects())(e().projectId)} world={world} named>
            <Show when={r()} fallback={<Text role="codeSmall" tone="muted" maxLines={1} text={trace.slice(0, 8)} />}>
              {(q: Accessor<Request>) => (
                <Row gap={6} align="center">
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
              )}
            </Show>
          </How>
        )}
      </Show>
      <RequestState traced={traced} why={why(traced().error)} />
      <Show when={r()}>
        {(q: Accessor<Request>) => (
          <>
            <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={4} testTag="request-title">
              {requestTitle(q())}
            </Text>
            <Text role="small" tone="warning" visible={!!traced().value?.cut} testTag="request-cut">
              It wrote more than this: only its last lines are here.
            </Text>
            <Rails
              request={q()}
              hueOf={hueOf}
              width={(iii.env.width || 390) / (wide() ? 2 : 1) - (wide() ? 48 : 32)}
              whole={room() === 'phone' ? 280 : 320}
              onLine={(l) => void copy(wholeLine(l))}
            />
          </>
        )}
      </Show>
    </Scroll>
  )
  return (
    <Page
      testTag="request"
      title="One request"
      top={<Silence world={world} />}
      actions={<IconButton testTag="copy-id" icon="copy" label="Copy its id" onPress={() => void copy(trace)} />}
    >
      <Gate world={world}>
        <Column weight={1}>
          <Show when={wide() && env() && r()} fallback={<Story />}>
            <Row weight={1} align="stretch">
              {/* As wide as each other, whatever is in them. */}
              <Column width={Math.floor(iii.env.width / 2)}>
                <Story />
              </Column>
              <Divider vertical />
              <Near env={env() as Env} trace={trace} request={r() as Request} hueOf={hueOf} />
            </Row>
          </Show>
          <Divider />
          <Deeds padding={[12, 16]}>
            <Deed own={!phone()}>
              <Button
                testTag="around-it"
                kind="outline"
                weight={phone() ? share() : undefined}
                onPress={() =>
                  void iii.nav.push('logs', { id, from: first() - 2 * SECOND, to: first() + 5 * MINUTE, view: 'lines' })
                }
              >
                Around it
              </Button>
            </Deed>
            <Show when={r() && env()}>
              {(e: Accessor<Env>) => (
                <HandButton
                  testTag="hand-request"
                  env={e()}
                  world={world}
                  problem={() => {
                    const q = r() as Request
                    return {
                      from: first() - MINUTE,
                      to: first() + q.total + MINUTE,
                      says: requestSays(q, trace),
                      deployment: q.steps[0].line.deployment,
                      worker: null,
                    }
                  }}
                  gets={() => ['its lines', 'how long each step took']}
                  kind="primary"
                  fill={phone()}
                />
              )}
            </Show>
          </Deeds>
        </Column>
      </Gate>
    </Page>
  )
}
