/** What can be done with a file of a message: the app fetches it from the worker by itself, and keeps nothing. */
import { IconButton, Image, iii, type JsonObject, Page } from '@iii-dev/native-ui'
import type { Message } from '../api'
import { act } from '../api'
import { hostFile, isPicture, size } from '../rows'

type File = Message['files'][number]

const sent = (message: string, f: { id: string; name: string; mime: string }) => ({
  file: hostFile(message, f.id),
  mime: f.mime,
  filename: f.name,
})
const share = (message: string, f: { id: string; name: string; mime: string }) => act(() => iii.share(sent(message, f)))
const save = (message: string, f: { id: string; name: string; mime: string }) =>
  act(async () => iii.ui.toast(`Saved: ${(await iii.saveFile(sent(message, f))).path}`, 'success'))

export async function openFile(m: { id: string }, f: File) {
  if (isPicture(f)) {
    void iii.nav.push('picture', { message: m.id, id: f.id, name: f.name, mime: f.mime, size: f.size })
    return
  }
  const what = await iii.ui.actionMenu(null, {
    title: f.name,
    subtitle: size(f.size),
    actions: [
      { label: 'Share…', icon: 'share' },
      { label: 'Save', icon: 'download' },
    ],
  })
  if (what === 0) await share(m.id, f)
  if (what === 1) await save(m.id, f)
}

export async function pickFile(m: Message) {
  if (m.files.length === 0) return
  if (m.files.length === 1) return openFile(m, m.files[0])
  const which = await iii.ui.actionMenu(null, {
    title: 'Files',
    actions: m.files.map((f) => ({ label: f.name, icon: isPicture(f) ? 'image' : 'file' })),
  })
  if (which >= 0) await openFile(m, m.files[which])
}

/** A picture on a page of its own, to look at it closely. */
export function PicturePage(props: { params: JsonObject }) {
  const message = String(props.params.message)
  const f = { id: String(props.params.id), name: String(props.params.name), mime: String(props.params.mime) }
  return (
    <Page
      testTag="picture"
      title={f.name}
      subtitle={size(Number(props.params.size) || 0)}
      actions={[
        <IconButton testTag="share" icon="share" label="Share" onPress={() => void share(message, f)} />,
        <IconButton testTag="save" icon="download" label="Save" onPress={() => void save(message, f)} />,
      ]}
    >
      <Image
        testTag="photo"
        weight={1}
        width={-1}
        zoom
        fit="contain"
        file={hostFile(message, f.id)}
        a11yLabel={f.name}
      />
    </Page>
  )
}
