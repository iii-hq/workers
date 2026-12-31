/** The buckets as a plain list, for an engine where nobody can say what arrived last: a cover would have nothing on it. */
import { createEffect, createList, type IconName, iii, List, ListRow } from '@iii-dev/native-ui'
import { bucketMenu, openFolder } from '../actions'
import type { Bucket } from '../api'
import { buckets, readBuckets, serviceOf } from '../latest'
import { problemOf } from '../problem'

interface Line {
  key: string
  icon: IconName
  about: string
}

const lineOf = (b: Bucket): Line => ({
  key: b.name,
  icon: (b.error ? 'triangle-alert' : (b.display?.icon ?? 'hard-drive')) as IconName,
  about: b.error
    ? problemOf({ code: 'BUCKET_UNAVAILABLE', message: b.error, stage: b.error_stage }, b.name).title
    : serviceOf(b),
})

export function PlainView() {
  const lines = createList<Line>({ key: 'key' })
  createEffect(() => lines.set([...(buckets() ?? [])].sort((a, b) => (a.name < b.name ? -1 : 1)).map(lineOf)))
  const changed = () => void readBuckets()
  return (
    <List
      testTag="buckets"
      weight={1}
      source={lines}
      dividers
      onRefresh={changed}
      footer={
        <ListRow
          testTag="another"
          title="Another bucket"
          icon="plus"
          onPress={() => void iii.nav.push('editor', {}).then(changed)}
        />
      }
      templates={[
        (row) => (
          <ListRow
            title={row.key}
            subtitle={row.about}
            icon={row.icon}
            chevron
            onPress={(b: Line) => openFolder(b.key, '')}
            onLongPress={(b: Line) => void bucketMenu(null, b.key, changed)}
          />
        ),
      ]}
    />
  )
}
