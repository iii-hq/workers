/**
 * Catalogue 11, the person's own files: an app that declares none of it and
 * asks what the iii app draws. The person chooses, sees what they chose and
 * what couldn't be taken, and each file goes to the worker or is dropped.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  For,
  type IiiError,
  Image,
  iii,
  Page,
  type PickedFile,
  Text,
} from '@iii-dev/native-ui'

function File(props: { file: PickedFile }) {
  const { file } = props
  const [said, setSaid] = createSignal('')
  const send = () =>
    file
      .sendTo<{ path: string }>(
        {
          fn: 'demo::add',
          args: {
            to: { room: 'r1', upload: `u${file.id}` },
            file: { name: '$name', mime: '$mime', size: '$size', width: '$width', height: '$height' },
            piece: { data: '$data', offset: '$offset', more: '$more', last: '$last' },
          },
        },
        { onProgress: (part) => setSaid(`${Math.round(part * 100)} %`) },
      )
      .then(
        ({ path }) => setSaid(path),
        (err: IiiError) => setSaid(err.code),
      )
  return (
    <Column>
      <Image src={file.preview ?? null} width={48} height={48} />
      <Text>{`${file.name}, ${file.mime}, ${file.size}`}</Text>
      <Button testTag={`send-${file.id}`} text="Send" onPress={() => void send()} />
      <Button testTag={`drop-${file.id}`} text="Remove" onPress={() => file.drop()} />
      <Text testTag={`said-${file.id}`}>{said()}</Text>
    </Column>
  )
}

function Root() {
  const [files, setFiles] = createSignal<PickedFile[]>([])
  const [said, setSaid] = createSignal('')
  const choose = async () => {
    try {
      const picked = await iii.files.pick({
        accept: ['image/*', 'video/mp4', '.pdf'],
        max: 5,
        maxBytes: 25 * 1024 * 1024,
        preview: true,
      })
      setFiles((all) => [...all, ...picked.files])
      setSaid(picked.refused.map(({ name, why }) => `${name}: ${why}`).join(', ') || 'all taken')
    } catch (err) {
      setSaid((err as IiiError).code)
    }
  }
  return (
    <Page title="Files">
      <Column gap={8}>
        <Text testTag="there">{iii.env.catalog >= 11 ? 'Choose files' : 'No files here'}</Text>
        <Button testTag="choose" text="Choose" onPress={() => void choose()} />
        <Text testTag="said">{said()}</Text>
        <For each={files()}>{(file) => <File file={file} />}</For>
      </Column>
    </Page>
  )
}

defineApp({ pages: { root: Root } })
