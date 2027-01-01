/** What somebody says aloud: the field while the person speaks, and the sheet where a voice message is heard. */
import {
  Button,
  Column,
  createSignal,
  HtmlView,
  IconButton,
  type JSX,
  Row,
  Segmented,
  Sheet,
  Show,
  Spacer,
  Spinner,
  StatusDot,
  Text,
  Waveform,
} from '@iii-dev/native-ui'
import type { Message } from './api'
import { call, say } from './api'
import { openFile } from './pages/files'
import type { Recorder } from './recorder'
import { clock } from './rows'

/** In place of the words and the buttons while the person speaks. `send`: what sends a message elsewhere. */
export const Speaking = (props: { of: Recorder; send: JSX.Element }) => {
  const r = props.of
  const waits = () => (r.words() ? null : r.asks())
  const line = () => {
    const now = waits()
    return now ? `To write the words down, the sound goes to ${now.name}.` : r.words() || (r.why() ?? '')
  }
  return (
    <Column gap={10} padding={[6, 0, 0, 0]}>
      <Waveform testTag="waves" source="mic" height={40} padding={[0, 6]} a11yLabel="Recording" />
      <Row visible={line() !== ''} gap={10} align="center" padding={[0, 6]}>
        <Text
          testTag="said"
          weight={1}
          role={r.words() ? 'body' : 'small'}
          tone={r.words() ? 'default' : 'muted'}
          text={line()}
        />
        <Show when={waits()}>
          <Button testTag="let-it" small onPress={() => void r.agree()}>
            Let it
          </Button>
        </Show>
      </Row>
      <Text testTag="note" visible={!!r.note()} role="small" tone="warning" padding={[0, 6]} text={r.note() ?? ''} />
      <Row gap={8} align="center">
        <IconButton testTag="throw-away" icon="trash-2" label="Throw it away" size={40} onPress={r.drop} />
        <StatusDot tone="alert" visible={!r.isOver()} pulse a11yLabel="Recording" />
        <Text testTag="how-long" role="code" text={clock(r.seconds())} />
        <Spacer weight={1} />
        {/* Without somebody who writes the words down there is nothing to choose. */}
        <Segmented
          testTag="as"
          visible={r.why() === null && !r.asks()}
          compact
          options={['Voice', 'Words']}
          selected={r.as() === 'voice' ? 0 : 1}
          onSelect={(at) => r.setAs(at === 0 ? 'voice' : 'words')}
        />
        {props.send}
      </Row>
    </Column>
  )
}

/** So much of a file is asked for at a time: base64 of it can be put one behind the other. */
const PART = 768 * 1024
/** The app takes a page of two million signs. At 16,000 samples a second that is 45 seconds. */
const LONGEST = 1_440_000

async function soundOf(m: Message, file: string): Promise<string> {
  let sound = ''
  for (let offset = 0, size = 1; offset < size; offset += PART) {
    const part = await call<{ data: string; size: number }>('file::part', { message: m.id, file, offset, length: PART })
    size = part.size
    sound += part.data
  }
  return sound
}

/**
 * A page that plays it. The app has no piece for a sound, but a page of its own may have one inside of it. It begins
 * at a press in the page, for no sound begins by itself.
 */
const page = (sound: string, peaks: readonly number[]) => `<!DOCTYPE html>
<meta name="viewport" content="width=device-width,initial-scale=1">
<style>
:root{color-scheme:light dark;--g:#fff;--i:#0a0a0a}
@media(prefers-color-scheme:dark){:root{--g:#171717;--i:#ededed}}
body{margin:0;height:64px;display:flex;align-items:center;gap:14px;background:var(--g);color:var(--i);font:500 13px ui-monospace,monospace}
button{flex:none;width:44px;height:44px;border:0;border-radius:50%;background:var(--i);color:var(--g);font-size:16px}
p{flex:1;height:40px;display:flex;align-items:center;gap:2px;margin:0;cursor:pointer}
i{flex:1;background:var(--i);opacity:.3}
i.on{opacity:1}
</style>
<button aria-label="Play">▶</button><p>${peaks.map((peak) => `<i style="height:${Math.max(8, peak)}%"></i>`).join('')}</p><span>0:00</span>
<audio src="data:audio/wav;base64,${sound}"></audio>
<script>
const [b,p,s,a]=['button','p','span','audio'].map(n=>document.querySelector(n)),bars=[...p.children]
const show=()=>{const t=a.currentTime,part=t/(a.duration||1);bars.forEach((x,n)=>x.className=n<part*bars.length?'on':'');s.textContent=Math.floor(t/60)+':'+String(Math.floor(t%60)).padStart(2,'0')
b.textContent=a.paused?'▶':'❚❚';b.ariaLabel=a.paused?'Play':'Pause';if(!a.paused)requestAnimationFrame(show)}
b.onclick=()=>a.paused?a.play():a.pause()
p.onclick=e=>{a.currentTime=(e.clientX-p.offsetLeft)/p.offsetWidth*(a.duration||0);show()}
a.onplay=a.onpause=a.onended=show
</script>`

/** The voice message, to hear it, and to have its file as any other. */
export function Player(props: { of: Message | null; onDismiss: () => void }) {
  return (
    <Sheet testTag="player" open={props.of !== null} title="Voice message" onDismiss={props.onDismiss}>
      <Show when={props.of} keyed>
        {(m: Message) => {
          const [html, setHtml] = createSignal<string | null>(null)
          const [why, setWhy] = createSignal<string | null>(null)
          const { file, words, peaks } = m.voice ?? { file: m.files[0], words: '', peaks: [] }
          if (file.size > LONGEST) setWhy('It is too long to be heard here. Save it, and open it from there.')
          else
            void soundOf(m, file.id).then(
              (sound) => setHtml(page(sound, peaks)),
              (error) => setWhy(say(error)),
            )
          return (
            <Column gap={14} padding={[0, 0, 16, 0]}>
              <Show when={!why()} fallback={<Text testTag="why" tone="secondary" text={why() ?? ''} />}>
                <Show when={html()} fallback={<Spinner padding={22} />}>
                  {(ready) => (
                    <HtmlView
                      testTag="sound"
                      height={64}
                      label="Voice message"
                      html={ready()}
                      onError={() => setWhy('It can not be heard here. Save it, and open it from there.')}
                    />
                  )}
                </Show>
              </Show>
              <Text visible={words !== ''} selectable text={words} />
              <Row>
                <Button testTag="sound-file" small icon="download" onPress={() => void openFile(m, file)}>
                  Share or save
                </Button>
              </Row>
            </Column>
          )
        }}
      </Show>
    </Sheet>
  )
}
