/**
 * Catalogue 5 gives Stat two slots: `control` (a Switch or a Button at its
 * end) and `footer` (a Slider, a Meter, under the value).
 */
import {
  Column,
  createSignal,
  defineApp,
  Meter,
  Page,
  Row,
  Scroll,
  Slider,
  Stat,
  Switch,
  Text,
} from '@iii-dev/native-ui'

function Root() {
  const [on, setOn] = createSignal(true)
  const [share, setShare] = createSignal(25)
  return (
    <Page title="Stat with a control">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Stat
            label="feature-flags"
            value="checkout-v2"
            control={<Switch checked={on()} onChange={setOn} />}
            footer={
              <Row gap={12} align="center">
                <Slider
                  weight={1}
                  a11yLabel="Share of people"
                  value={share()}
                  step={5}
                  enabled={on()}
                  onChange={setShare}
                />
                <Text role="code">{`${share()}%`}</Text>
              </Row>
            }
          />
          <Stat
            label="signups-today"
            value="128"
            detail="of 200"
            footer={<Meter values={[128]} max={200} hues={['blue']} />}
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
