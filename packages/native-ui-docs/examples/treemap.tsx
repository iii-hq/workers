/**
 * Treemap splits its box into tiles as large as their `value`, stronger by
 * `heat`. A tap selects a tile (`onSelect`); a second tap on the selected
 * one, or a double tap, opens it (`onOpen`): go inside.
 */
import { Button, Column, createSignal, defineApp, Page, Scroll, Treemap, type TreemapItem } from '@iii-dev/native-ui'

const SCOPES: TreemapItem[] = [
  { id: 'sessions', label: 'sessions', detail: '1,204 keys', value: 420_000, heat: 0.55 },
  { id: 'orders', label: 'orders', detail: '214 keys', value: 310_000, heat: 0.9 },
  { id: 'inventory', label: 'inventory', detail: '880 keys', value: 128_000, heat: 0.35 },
  { id: 'harness', label: 'harness', detail: '36 keys', value: 74_000, heat: 0.3 },
  { id: 'flags', label: 'feature-flags', detail: '12 keys', value: 21_000, heat: 1, hue: 'amber' },
]

function Root() {
  const [inside, setInside] = createSignal<string>()
  const [tile, setTile] = createSignal<string>()
  const keys = (scope: string): TreemapItem[] =>
    Array.from({ length: 16 }, (_, i) => ({
      id: `${scope}/${i}`,
      label: `${scope}_${1042 - i}`,
      value: 8000 * 0.8 ** i,
    }))
  return (
    <Page title={inside() ?? 'Space by scope'}>
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Treemap
            height={280}
            hue="blue"
            items={inside() ? keys(inside() as string) : SCOPES}
            selected={tile()}
            onSelect={setTile}
            onOpen={(id) => {
              if (inside()) return
              setInside(id)
              setTile(undefined)
            }}
          />
          <Button kind="outline" enabled={inside() !== undefined} onPress={() => setInside(undefined)}>
            All scopes
          </Button>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
