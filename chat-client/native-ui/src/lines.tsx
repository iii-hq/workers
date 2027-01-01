/** What the views share: a list of things that were said, or of places, in parts, and the tabs over it. */
import {
  Avatar,
  Badge,
  type Bound,
  type createList,
  type IconName,
  type JSX,
  List,
  ListRow,
  Row,
  Segmented,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { LEAD } from './parts'

/** One row. Of `kind` 1 it is the name of a part. */
export interface Line {
  key: string
  kind: 0 | 1
  title: string
  subtitle: string
  subtitleTone: Tone
  /** Whose picture stands before it; with an icon, a tile. */
  who: string
  icon: IconName | null
  shape: 'circle' | 'rounded'
  at: number
  hasAt: boolean
  count: string
  hasCount: boolean
  /** What a button in the row does, for a page that draws one. */
  act: string
  hasAct: boolean
  /** It has a menu, for a page that draws one. */
  more: boolean
  /** What the page itself keeps with a row, such as where it leads. */
  to: { conversation: string; message?: string; thread?: string }
}

const EMPTY: Line = {
  key: '',
  kind: 0,
  title: '',
  subtitle: '',
  subtitleTone: 'faint',
  who: '',
  icon: null,
  shape: 'circle',
  at: 0,
  hasAt: false,
  count: '',
  hasCount: false,
  act: '',
  hasAct: false,
  more: false,
  to: { conversation: '' },
}

export const line = (key: string, title: string, more: Partial<Line> = {}): Line => ({
  ...EMPTY,
  key,
  title,
  hasAt: !!more.at,
  hasCount: !!more.count,
  hasAct: !!more.act,
  shape: more.icon && more.icon !== 'users' ? 'rounded' : 'circle',
  ...more,
})

/** The name of a part, with its lines: nothing when it has none. */
export const part = (title: string, lines: readonly Line[]): Line[] =>
  lines.length === 0 ? [] : [{ ...EMPTY, key: `part ${title}`, kind: 1, title }, ...lines]

export const Ago = (props: { row: Bound<Line> }) => (
  <Timestamp visible={props.row.hasAt} at={props.row.at} style="short" role="small" tone="faint" />
)

export function Lines(props: {
  testTag: string
  source: ReturnType<typeof createList<Line>>
  /** Of the title: two, and three where it is all there is to read. */
  lines?: number
  onOpen: (line: Line) => void
  onHold?: (line: Line) => void
  onRefresh?: () => void
  /** In place of the count and the time. */
  trailing?: (row: Bound<Line>) => JSX.Element
  header?: JSX.Element
  footer?: JSX.Element
  empty: JSX.Element
}) {
  return (
    <List
      testTag={props.testTag}
      weight={1}
      source={props.source}
      header={props.header}
      footer={props.footer}
      empty={props.empty}
      onRefresh={props.onRefresh}
      templates={[
        (row) => (
          <ListRow
            title={row.title}
            titleLines={props.lines ?? 2}
            subtitle={row.subtitle}
            subtitleTone={row.subtitleTone}
            leading={<Avatar name={row.who} icon={row.icon} shape={row.shape} size={LEAD} />}
            onPress={(item: Line) => props.onOpen(item)}
            onLongPress={props.onHold ? (item: Line) => props.onHold?.(item) : undefined}
            trailing={
              props.trailing ? (
                props.trailing(row)
              ) : (
                <Row gap={8} align="center">
                  <Badge visible={row.hasCount} text={row.count} />
                  <Ago row={row} />
                </Row>
              )
            }
          />
        ),
        (row) => <Text role="micro" tone="muted" padding={[18, 16, 6, 16]} text={row.title} />,
      ]}
    />
  )
}

/** The parts of a page, for its `top`. A count stands in the words, "Pins 2", and only where there is one. */
export const Tabs = (props: {
  of: readonly { label: string; count?: number }[]
  at: number
  onSelect: (index: number) => void
}) => (
  <Row padding={[8, 12]}>
    <Segmented
      testTag="tabs"
      weight={1}
      options={props.of.map((t) => (t.count ? `${t.label} ${t.count}` : t.label))}
      selected={props.at}
      onSelect={props.onSelect}
    />
  </Row>
)
