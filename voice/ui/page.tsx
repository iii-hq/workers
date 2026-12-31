/**
 * Entry for the voice worker's injected console UI — compiled by esbuild
 * (react and @iii-dev/console-ui external) into dist/page.js, served as a
 * `script` asset (a `ade::ui::asset` observer); styles.css ships as its
 * own `style` asset. `setup(host)` creates one shared dictation controller and
 * registers the voice page, its palette commands, the mic (in the composer
 * toolbar when the console has that slot, otherwise as a chat-header chip),
 * the mic in every other box where sentences are written,
 * the live-transcript row above the composer, the way back to a dictation as it was said, what to do when the mic
 * cannot listen, and the read-aloud turn summary.
 */

import type { Host } from '@iii-dev/console-ui'
import { AsSaidBar, createVoiceAsSaid } from './src/as-said'
import { createVoiceSessionChip } from './src/chip'
import { createVoiceComposerAction } from './src/composer'
import { createVoiceConfigForm } from './src/configuration'
import { installFieldMic } from './src/field-mic'
import { installDictationKeys } from './src/keys'
import { AsSaid } from './src/lib/as-said'
import { createDictationController } from './src/lib/dictation'
import { DictationNotice, MicHelp } from './src/lib/mic-help'
import { installReady } from './src/lib/ready'
import type { ComposerCapableChat } from './src/lib/types'
import { createVoiceLiveSummary } from './src/live'
import { VoicePage } from './src/page'
import { createVoiceTurnSummary } from './src/turn-summary'

export default function setup(host: Host) {
  const controller = createDictationController(host)
  // Hold fn or right Option anywhere, chat or IDE, and the text lands where you type.
  const asSaid = new AsSaid()
  const keys = installDictationKeys(host, controller, asSaid)
  const ready = installReady(host, controller)
  const removeFieldMic = installFieldMic(host, controller, keys, ready)
  const chat = host.chat as (Host['chat'] & ComposerCapableChat) | undefined

  host.pages.register({
    id: 'voice',
    title: 'voice',
    configurationId: 'voice',
    render: (props) => <VoicePage host={host} controller={controller} {...props} />,
  })
  host.configForms.register('voice', createVoiceConfigForm(host))

  host.commands?.register('voice', [
    {
      id: 'open',
      title: 'Open voice',
      run: () => host.panels?.open({ pageId: 'voice', context: {} }),
    },
    {
      id: 'dictate',
      title: 'Start dictation',
      detail: 'Open voice and start listening',
      run: () => host.panels?.open({ pageId: 'voice', context: { action: 'dictate' } }),
    },
    {
      id: 'transcribe',
      title: 'Transcribe an audio file',
      run: () => host.panels?.open({ pageId: 'voice', context: { action: 'transcribe' } }),
    },
  ])

  const inComposer = typeof chat?.registerComposerAction === 'function'
  if (inComposer) chat?.registerComposerAction?.(createVoiceComposerAction(host, controller, keys, ready))
  else chat?.registerSessionChip(createVoiceSessionChip(host, controller))
  chat?.registerTurnSummary?.(createVoiceLiveSummary(controller, inComposer, keys.forField))
  chat?.registerTurnSummary?.(createVoiceAsSaid(asSaid))
  chat?.registerTurnSummary?.(createVoiceTurnSummary(host))
  host.overlays?.register({
    id: 'voice-dictation',
    render: () => (
      <>
        <MicHelp host={host} controller={controller} />
        <DictationNotice controller={controller} onText={(text) => void keys.finish(text)} onInsert={keys.insertHeard} />
        <AsSaidBar asSaid={asSaid} />
      </>
    ),
  })

  return () => {
    removeFieldMic()
    keys.dispose()
    ready.dispose()
    asSaid.end()
    void controller.cancel()
  }
}
