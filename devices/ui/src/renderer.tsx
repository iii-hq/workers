import { ActionLine, Badge, type FunctionCallMessage, type FunctionCallRenderer, MetaRow } from '@iii-dev/console-ui'
import { Smartphone } from '@iii-workers/icons'

type Obj = Record<string, unknown>
const obj = (value: unknown): Obj | null =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Obj) : null
const str = (value: unknown) => (typeof value === 'string' && value ? value : null)

/** The worker's answer, bare or inside the harness's `{ content, details }`. */
function shotOf(output: unknown) {
  const outer = obj(output)
  const inner = obj(outer?.details)
  const value = Array.isArray(inner?.content) ? inner : outer
  const blocks = Array.isArray(value?.content) ? value.content.map(obj) : []
  const data = str(blocks.find((block) => block?.type === 'image')?.data)
  return data ? { src: `data:image/jpeg;base64,${data}`, model: str(obj(value?.details)?.model) ?? 'the device' } : null
}

/** A screenshot in the chat, as the model saw it. Anything else is the console's own card. */
function render(message: FunctionCallMessage) {
  if (message.pendingApproval || message.running) return null
  const shot = shotOf(message.output)
  if (!shot) return null
  return (
    <div className="devices-ui-shot">
      <MetaRow>
        <Badge variant="accent">screenshot</Badge>
      </MetaRow>
      <ActionLine icon={<Smartphone size={16} aria-hidden />} tone="ink">
        {shot.model}
      </ActionLine>
      <img src={shot.src} alt={`Screen of ${shot.model}`} loading="lazy" className="devices-ui-shot-img" />
    </div>
  )
}

export const screenshotRenderer: FunctionCallRenderer = {
  id: 'devices/page.js#screenshot',
  isMatch: (functionId) => functionId === 'devices::screenshot',
  tryRender: render,
  metadata: { display: true },
}

const CLOSING: Record<string, string> = {
  deleted: 'deletes everything on it',
  shut_down: 'shuts it down',
  left_running: 'leaves it running',
  given_back: 'gives the phone back to its pool',
}

/** The question before `devices::close-any`. The worker refuses when it isn't true of the device. */
function question(message: FunctionCallMessage) {
  const input = obj(message.input)
  const model = str(input?.model)
  const by = str(input?.opened_by)
  const closing = str(input?.closing)
  if (!model || !by) return null
  return (
    <div className="devices-ui-shot">
      <MetaRow>
        <Badge variant="warn">{CLOSING[closing ?? ''] ?? 'can delete everything on it'}</Badge>
      </MetaRow>
      <ActionLine icon={<Smartphone size={16} aria-hidden />} tone="ink">
        Close {model}, opened by {by === 'a person' || by === 'another chat' ? by : `“${by}”`}
      </ActionLine>
    </div>
  )
}

export const closeRenderer: FunctionCallRenderer = {
  id: 'devices/page.js#close',
  isMatch: (functionId) => functionId === 'devices::close-any',
  tryRender: () => null,
  tryRenderPreview: question,
}
