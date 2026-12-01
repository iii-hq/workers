/**
 * `iii.nav.push(page, params)` opens a page declared in defineApp and resolves
 * with what it pops (`usePage().pop(result)`), or null on Back. Also `replace` and `popToRoot`.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  For,
  type Hue,
  iii,
  ListRow,
  Page,
  type PageRef,
  StatusDot,
  Text,
  usePage,
} from '@iii-dev/native-ui'

const COLORS: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose']

function Root() {
  const [color, setColor] = createSignal<string>('none')
  const pick = async () => {
    const picked = await iii.nav.push<string>('pick', { current: color() })
    if (picked !== null) setColor(picked)
  }
  return (
    <Page title="Navigation">
      <Column gap={10} padding={16}>
        <Text>{`Color: ${color()}`}</Text>
        <Button kind="primary" icon="palette" onPress={() => void pick()}>
          Pick a color
        </Button>
        <Button icon="layers" onPress={() => void iii.nav.push('step', { depth: 1 })}>
          Go three pages deep
        </Button>
        <Button kind="outline" icon="square-plus" onPress={() => void iii.nav.push('about')}>
          A modal page
        </Button>
      </Column>
    </Page>
  )
}

function Pick(props: { page: PageRef }) {
  const page = usePage()
  const current = String(props.page.params.current ?? 'none')
  return (
    <Page title="Pick a color" subtitle={`Now: ${current}`}>
      <Column gap={0}>
        <For each={COLORS}>
          {(hue) => (
            <ListRow
              title={hue}
              leading={<StatusDot hue={hue} size={12} />}
              selected={hue === current}
              onPress={() => page.pop(hue)}
            />
          )}
        </For>
      </Column>
    </Page>
  )
}

function Step(props: { page: PageRef }) {
  const page = usePage()
  const depth = Number(props.page.params.depth ?? 1)
  return (
    <Page title={`Step ${depth}`} subtitle="Back goes one page up">
      <Column gap={10} padding={16}>
        {depth < 3 ? (
          <Button kind="primary" onPress={() => void iii.nav.push('step', { depth: depth + 1 })}>
            {`Push step ${depth + 1}`}
          </Button>
        ) : (
          <Button kind="primary" onPress={() => page.replace('done', { depth })}>
            Replace this page with Done
          </Button>
        )}
        <Button kind="outline" onPress={() => iii.nav.popToRoot()}>
          popToRoot
        </Button>
      </Column>
    </Page>
  )
}

function Done(props: { page: PageRef }) {
  return (
    <Page title="Done">
      <Column gap={10} padding={16}>
        <Text>{`This page replaced step ${String(props.page.params.depth)}: Back skips it.`}</Text>
        <Button onPress={() => iii.nav.popToRoot()}>Back to the start</Button>
      </Column>
    </Page>
  )
}

function About() {
  return (
    <Page title="About">
      <Column gap={10} padding={16}>
        <Text>A modal page: the host draws an X instead of the back chevron.</Text>
      </Column>
    </Page>
  )
}

defineApp({
  catalog: 2,
  pages: { root: Root, pick: Pick, step: Step, done: Done, about: { component: About, modal: true } },
})
