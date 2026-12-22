/** One computer, live (D12): only looking. The picture follows where it was last pressed, large enough to read. */
import {
  Button,
  Card,
  Column,
  Icon,
  IconButton,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
  useContext,
} from '@iii-dev/native-ui'
import { push, stop } from '../actions'
import { groups } from '../model/acts'
import type { Session } from '../model/api'
import { verb } from '../model/words'
import { actsOf, machineOf, nameOf, none, OnScreen, session, sessions, stuck } from '../store'
import {
  ActRow,
  Each,
  isWide,
  LiveScreen,
  More,
  Quiet,
  Section,
  SIDE,
  Since,
  stateOf,
  Touched,
  tall,
  useBusy,
  useMeant,
  useView,
  Waiting,
} from '../ui'
import { DeskPage } from './desk'
import { Gone } from './gone'
import { go } from './wall'

export function LivePage(props: { params: JsonObject }) {
  const of = () => session(String(props.params.session ?? ''))
  return (
    <Show
      when={sessions()}
      fallback={
        <Page title="Computer">
          <Waiting />
        </Page>
      }
    >
      <Show when={of()} fallback={<Gone />}>
        {(s: () => Session) => (
          <Show when={isWide()} fallback={<Live of={s()} />}>
            <DeskPage open={s().session} />
          </Show>
        )}
      </Show>
    </Show>
  )
}

function Live(props: { of: Session }) {
  const view = useView(() => props.of, true, { follow: true })
  const [busy, once] = useBusy()
  // They are where "Give it back" was on the page that was just closed.
  const meant = useMeant(useContext(OnScreen))
  const mine = () => actsOf(props.of.computer)
  /** The whole screen takes the room it needs; a part of it, all there is for it. */
  const height = () => {
    const room = Math.round(Math.min(420, Math.max(200, iii.env.height * 0.38)))
    return view.near() || !props.of.sees ? room : Math.min(room, tall(props.of, iii.env.width))
  }
  return (
    <Page
      title={nameOf(props.of)}
      subtitle={stateOf(props.of).text}
      actions={
        <>
          <IconButton
            testTag="only-screen"
            icon="maximize-2"
            label="Only the screen"
            visible={props.of.sees}
            onPress={() => push('sideways', { session: props.of.session, watch: true })}
          />
          <More of={props.of} />
        </>
      }
      bottom={
        <Row gap={12} padding={[12, 16]}>
          <Button
            testTag="stop"
            kind="outline"
            icon="circle-stop"
            loading={busy()}
            onPress={() => meant() && void once(() => stop(props.of).then((gone) => gone && iii.nav.popToRoot()))}
          >
            Stop
          </Button>
          <Button
            testTag="wheel"
            weight={1}
            kind="primary"
            icon="hand"
            visible={props.of.sees}
            onPress={() => meant() && go.wheel(props.of)}
          >
            Take control
          </Button>
        </Row>
      }
    >
      <Column weight={1}>
        <LiveScreen of={props.of} view={view} height={height()} />
        <Row gap={8} padding={[4, 16]} align="center" visible={props.of.sees}>
          <Text role="small" tone="muted" weight={1} testTag="watching">
            Only watching. Take control to click and type yourself.
          </Text>
          <Button testTag="near" kind="ghost" small onPress={() => view.toggle()}>
            {view.near() ? 'Whole screen' : 'Larger'}
          </Button>
        </Row>
        <Scroll weight={1}>
          <Column gap={16} padding={[16, 0]}>
            <Show when={stuck(props.of)}>
              {(st) => (
                <Column padding={[0, SIDE]}>
                  <Card
                    tone="attention"
                    testTag="stuck"
                    onPress={() => go.did({ computer: props.of.computer, act: st().act.id })}
                  >
                    <Row gap={12} align="center">
                      <Touched act={st().act} width={104} height={64} />
                      <Column weight={1} gap={2}>
                        <Text role="strong" testTag="stuck-text">
                          {st().clicks
                            ? `${verb(st().act)} here ${st().count} times`
                            : `The last ${st().count} actions`}
                        </Text>
                        <Row gap={4}>
                          <Text role="small" tone="attention">
                            Nothing changed, at
                          </Text>
                          <Timestamp at={st().act.at} style="time" role="small" tone="attention" />
                        </Row>
                      </Column>
                      <Icon name="chevron-right" tone="muted" size={16} />
                    </Row>
                  </Card>
                </Column>
              )}
            </Show>
            <Section
              testTag="acts"
              title="WHAT IT DID"
              aside={
                <Show when={mine().length}>
                  <Since word="All since" at={mine()[mine().length - 1]?.at ?? null} />
                </Show>
              }
            >
              <Show when={mine().length} fallback={<Quiet>{none()}</Quiet>}>
                <Column>
                  <Each of={groups(mine().slice(0, 60), machineOf).slice(0, 20)} by={(g) => g.act.id}>
                    {(g) => (
                      <ActRow group={g()} onPress={() => go.did({ computer: props.of.computer, act: g().act.id })} />
                    )}
                  </Each>
                </Column>
              </Show>
            </Section>
          </Column>
        </Scroll>
      </Column>
    </Page>
  )
}
