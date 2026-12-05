/**
 * CodeView shows code in the app's code theme: `language` colors it (diff
 * colors added and removed lines), with line numbers, marked lines and `onSelect(line)`.
 */
import { CodeView, Column, createSignal, defineApp, Page, Scroll, Segmented, Switch, Text } from '@iii-dev/native-ui'

const TSX = `import { defineApp, Page, Text } from '@iii-dev/native-ui'

/** The root page: one line of text. */
export function Root() {
  const name = 'catalogue 3'
  return <Page title="Hello"><Text role="title">Hello, {name}!</Text></Page>
}

defineApp({ catalog: 3, pages: { root: Root } })`

const DIFF = `@@ -12,6 +12,8 @@ export function Chart(props: ChartProps) {
   const series = normalize(props.series)
-  const max = Math.max(...series.flat())
+  const values = series.flat().filter((v) => v != null)
+  const max = props.max ?? Math.max(...values)
   return draw(series, max)
 }`

const RUST = `fn main() {
    let names = ["ada", "grace", "linus"];
    for (i, name) in names.iter().enumerate() {
        println!("{i}: {name}, a line long enough to scroll sideways on a phone");
    }
}`

function Root() {
  const [line, setLine] = createSignal<number | null>(null)
  const [sample, setSample] = createSignal(0)
  const [wrap, setWrap] = createSignal(false)
  return (
    <Page title="CodeView">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            tsx, line numbers from 40, lines 43 to 45 marked
          </Text>
          <CodeView language="tsx" lineNumbers startLine={40} highlight={[[43, 45]]} onSelect={(n) => setLine(n)}>
            {TSX}
          </CodeView>
          <Text role="small" tone="muted">
            {line() === null ? 'Tap a line' : `onSelect: line ${line()}`}
          </Text>
          <Segmented options={['diff', 'rust']} selected={sample()} onSelect={setSample} compact />
          <Switch label="wrap" checked={wrap()} onChange={setWrap} />
          <CodeView language={sample() === 0 ? 'diff' : 'rust'} lineNumbers={sample() === 1} wrap={wrap()} selectable>
            {sample() === 0 ? DIFF : RUST}
          </CodeView>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
