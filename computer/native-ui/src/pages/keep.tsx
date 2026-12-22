/** What stays of what was done, where, and how to change it. */
import { Button, Column, createSignal, iii, Row, Show, Switch, Text } from '@iii-dev/native-ui'
import { keep, keeps, sessions } from '../store'
import { useBusy } from '../ui'

const DAYS = 3

const onDisk = () => keeps().pictureDays > 0

function said(): string {
  const k = keeps()
  if (!k.enabled) return ''
  const list = `The list stays for ${k.days} days, with how many characters were typed and never which ones.`
  return onDisk()
    ? `${list} The pictures are on the disk of the engine’s computer for ${k.pictureDays} days, at most ${k.pictureMb} MB. Turn this off and they are deleted there; a phone that showed one may hold its copy for up to 7 days.`
    : `${list} The pictures are only in memory: the oldest go first, and all of them when the worker stops.`
}

export function KeepNote() {
  const [busy, once] = useBusy()
  /** What the switch shows while it is asked and answered: the device moves it at once, and a no puts it back. */
  const [wanted, setWanted] = createSignal<boolean | null>(null)
  const change = async (on: boolean) => {
    setWanted(on)
    await once(() => setKept(on))
    setWanted(null)
  }
  const setKept = async (on: boolean) => {
    if (on) {
      const ok = await iii.ui.confirm({
        title: `Keep the pictures for ${DAYS} days?`,
        message:
          'They are written to the disk of the engine’s computer, with everything the screens show: mail, chats, what is typed in the open.',
        confirm: 'Keep them',
      })
      if (!ok) return
    }
    await keep({ picture_days: on ? DAYS : 0 })
  }
  const forget = () =>
    once(async () => {
      const ok = await iii.ui.confirm({
        title: 'Stop remembering what they do?',
        message: 'The list and its pictures are deleted now, and nothing new is written down.',
        confirm: 'Stop and delete',
        destructive: true,
      })
      if (ok) await keep({ enabled: false })
    })
  return (
    <Column gap={12} padding={16} testTag="keep" visible={!!sessions()}>
      <Show
        when={keeps().enabled}
        fallback={
          <Button testTag="remember" loading={busy()} onPress={() => void once(() => keep({ enabled: true }))}>
            Remember what they do
          </Button>
        }
      >
        <Text role="small" tone="muted" testTag="keep-said">
          {said()}
        </Text>
        <Row gap={12} align="center">
          <Text weight={1}>{`Keep the pictures for ${onDisk() ? keeps().pictureDays : DAYS} days`}</Text>
          <Switch
            testTag="keep-pictures"
            label={`Keep the pictures for ${DAYS} days`}
            checked={wanted() ?? onDisk()}
            enabled={!busy()}
            onChange={(on) => void change(on)}
          />
        </Row>
        <Button testTag="forget" kind="ghost" small onPress={() => void forget()}>
          Don’t remember what they do
        </Button>
      </Show>
    </Column>
  )
}
