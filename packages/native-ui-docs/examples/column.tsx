/**
 * Column stacks its children top to bottom: `gap` between them, `align`
 * across (start, center, end, stretch) and `justify` along, when it has room to spare.
 */
import {
  Badge,
  Button,
  Card,
  Column,
  type CrossAlign,
  createSignal,
  defineApp,
  type MainArrange,
  Page,
  Scroll,
  Segmented,
  Text,
} from '@iii-dev/native-ui'

const ALIGN: CrossAlign[] = ['start', 'center', 'end', 'stretch']
const JUSTIFY: MainArrange[] = ['start', 'center', 'end', 'spaceBetween', 'spaceAround']

function Root() {
  const [align, setAlign] = createSignal(0)
  const [justify, setJustify] = createSignal(0)
  return (
    <Page title="Column">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            align
          </Text>
          <Segmented options={ALIGN} selected={align()} onSelect={setAlign} compact />
          <Text role="micro" tone="muted">
            justify
          </Text>
          <Segmented
            options={['start', 'center', 'end', 'between', 'around']}
            selected={justify()}
            onSelect={setJustify}
            compact
          />
          <Card>
            <Column height={220} gap={8} align={ALIGN[align()]} justify={JUSTIFY[justify()]}>
              <Button kind="soft" icon="sparkles">
                A button
              </Button>
              <Badge variant="accent">A badge</Badge>
              <Text>Some text, the third child</Text>
            </Column>
          </Card>
          <Text role="small" tone="muted">
            {`align="${ALIGN[align()]}" justify="${JUSTIFY[justify()]}" gap={8}`}
          </Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 1, pages: { root: Root } })
