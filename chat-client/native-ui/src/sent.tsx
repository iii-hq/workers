/** A file or a link that somebody sent, as a row: in the details of a conversation and in the search. */
import {
  Avatar,
  type Bound,
  type HostFile,
  type IconName,
  Image,
  iii,
  ListRow,
  Row,
  Timestamp,
} from '@iii-dev/native-ui'
import type { SentItem } from './api'
import { showAt } from './links'
import { openFile } from './pages/files'
import { dots } from './parts'
import { fileIcon, hostFile, isPicture, size } from './rows'

const SIDE = 36

export interface SentLine {
  key: string
  title: string
  subtitle: string
  at: number
  icon: IconName | null
  picture: HostFile | null
  hasPicture: boolean
  hasTile: boolean
}

export const sentKey = (it: SentItem) => `${it.message} ${it.file?.id ?? it.url}`

export function sentLine(it: SentItem): SentLine {
  const { file } = it
  const picture = !!file && isPicture(file)
  return {
    key: sentKey(it),
    title: it.name,
    subtitle: dots(file ? size(file.size) : it.host, it.person.display_name),
    at: it.at,
    icon: file ? fileIcon(file) : 'link',
    picture: file && picture ? hostFile(it.message, file.id) : null,
    hasPicture: picture,
    hasTile: !picture,
  }
}

const toMessage = (it: SentItem) => showAt({ conversation: it.conversation, message: it.message, thread: it.thread })

function openSent(it: SentItem): void {
  if (it.file) void openFile({ id: it.message }, it.file)
  // The host takes no other scheme and asks before it opens one.
  else if (it.url && /^https?:/i.test(it.url)) void iii.openUrl(it.url)
}

async function menu(it: SentItem) {
  const which = await iii.ui.actionMenu(null, {
    title: it.name,
    actions: [
      { label: it.file ? 'Open' : 'Open link', icon: it.file ? 'file' : 'link' },
      { label: 'Go to the message', icon: 'message-square' },
    ],
  })
  if (which === 0) openSent(it)
  if (which === 1) toMessage(it)
}

/** For a List of [`SentLine`]s. `find` gives what a row is of. */
export const SentRow = (props: { row: Bound<SentLine>; find: (key: string) => SentItem | undefined }) => {
  const on = (does: (it: SentItem) => unknown) => (row: SentLine) => {
    const it = props.find(row.key)
    if (it) void does(it)
  }
  return (
    <ListRow
      title={props.row.title}
      subtitle={props.row.subtitle}
      leading={
        <Row>
          <Image
            visible={props.row.hasPicture}
            file={props.row.picture}
            width={SIDE}
            height={SIDE}
            fit="cover"
            radius={8}
            a11yLabel="Picture"
          />
          <Avatar visible={props.row.hasTile} name="" shape="rounded" icon={props.row.icon} size={SIDE} />
        </Row>
      }
      onPress={on(openSent)}
      onLongPress={on(menu)}
      trailing={<Timestamp at={props.row.at} style="short" role="codeSmall" tone="faint" />}
    />
  )
}
