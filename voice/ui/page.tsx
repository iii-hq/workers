/**
 * Entry for the voice worker's injected console UI — compiled by esbuild
 * (react and @iii-dev/console-ui external) into dist/page.js, served as a
 * `script` asset (a `ade::ui::asset` observer); styles.css ships as its
 * own `style` asset. `setup(host)` creates one shared dictation controller and
 * registers the voice page, its palette commands, the mic (in the composer
 * toolbar when the console has that slot, otherwise as a chat-header chip),
 * the live-transcript row above the composer, the way back to a dictation as it was said, what to do when the mic
 * cannot listen, the read-aloud turn summary, and the button that reads a reply.
 */

import type { Host } from '@iii-dev/console-ui'
import { AsSaidBar, createVoiceAsSaid } from './src/as-said'
import { createVoiceSessionChip } from './src/chip'
import { createVoiceComposerAction, NO_MIC } from './src/composer'
import { createVoiceConfigForm } from './src/configuration'
import { installDictationKeys } from './src/keys'
import { AsSaid } from './src/lib/as-said'
import { createDictationController } from './src/lib/dictation'
import { DictationNotice, MicHelp } from './src/lib/mic-help'
import type { ComposerCapableChat, ReplyCapableChat } from './src/lib/types'
import { canDictate, canRead, dictationWasOff, maySpeak, rememberDictation, type Standing, whileOn } from './src/lib/while-on'
import { createVoiceLiveSummary } from './src/live'
import { VoicePage } from './src/page'
import { PlayerElsewhere, playerInChat } from './src/read/player'
import { Reading } from './src/read/reading'
import { readReply } from './src/read/reply-button'
import { createVoiceTurnSummary } from './src/turn-summary'

export default function setup(host: Host) {
  const controller = createDictationController(host)
  const asSaid = new AsSaid()
  const reading = new Reading(host.iii)
  const chat = host.chat as (Host['chat'] & ComposerCapableChat & ReplyCapableChat) | undefined
  const inComposer = typeof chat?.registerComposerAction === 'function'
  let dictates = false
  const dictation = () => {
    dictates = true
    // Hold fn or right Option anywhere, chat or IDE, and the text lands where you type.
    const keys = installDictationKeys(host, controller, asSaid)
    controller.whenSwitchedOff(keys.finish)
    const offs = [
      inComposer
        ? chat?.registerComposerAction?.(createVoiceComposerAction(host, controller, keys))
        : chat?.registerSessionChip(createVoiceSessionChip(host, controller)),
      chat?.registerTurnSummary?.(createVoiceLiveSummary(controller, inComposer)),
      chat?.registerTurnSummary?.(createVoiceAsSaid(asSaid)),
    ]
    return (leaving: boolean) => {
      dictates = false
      for (const off of offs) off?.()
      const end = async () => {
        // Switched off in the middle of a sentence: what was said still arrives where it was said for.
        const text = !leaving && controller.listening ? await controller.stop() : ''
        if (text) keys.finish(text)
        keys.dispose()
      }
      if (leaving) void controller.cancel()
      void end()
    }
  }
  const withdraw = whileOn(host, [
    { when: canDictate, put: dictation },
    ...(chat?.registerComposerAction ? [{ when: (now: Standing) => !canDictate(now), meanwhile: dictationWasOff(), put: () => chat.registerComposerAction!(NO_MIC) }] : []),
    ...(chat?.registerReplyAction ? [{ when: canRead, put: () => chat.registerReplyAction!(readReply(reading)) }] : []),
    ...(chat?.registerTurnSummary ? [
      { when: maySpeak, put: () => {
        const off = chat.registerTurnSummary!(playerInChat(reading))
        return () => {
          reading.stop()
          off()
        }
      } },
      // The row asks what it shows when it comes; the switches it follows by itself.
      { when: (now: Standing) => maySpeak(now) && `${now.chat_controls} ${now.tts.available}`,
        put: () => chat.registerTurnSummary!(createVoiceTurnSummary(host, reading)) },
    ] : []),
  ], reading.forgetWhoReads, (now) => {
    rememberDictation(canDictate(now))
    reading.setParts({ read_aloud: now.parts?.read_aloud !== false, voice_chat: now.parts?.voice_chat !== false })
  })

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
      enabled: () => dictates,
      run: () => host.panels?.open({ pageId: 'voice', context: { action: 'dictate' } }),
    },
    {
      id: 'transcribe',
      title: 'Transcribe an audio file',
      run: () => host.panels?.open({ pageId: 'voice', context: { action: 'transcribe' } }),
    },
  ])

  // The microphone would hear the voice. An answer that is only now read waits too; what somebody asks for while
  // they dictate does not.
  const offDictation = [
    controller.subscribe(() => { if (controller.listening) reading.playback.pause() }),
    reading.playback.subscribe(() => {
      if (controller.listening && reading.playback.getState().phase === 'loading' && !reading.reader.now()?.asked) reading.playback.pause()
    }),
  ]
  host.overlays?.register({
    id: 'voice-dictation',
    render: () => (
      <>
        <MicHelp host={host} controller={controller} />
        <DictationNotice controller={controller} />
        <AsSaidBar asSaid={asSaid} />
        <PlayerElsewhere reading={reading} />
      </>
    ),
  })

  return () => {
    withdraw()
    for (const off of offDictation) off()
    reading.dispose()
    asSaid.end()
    void controller.cancel()
  }
}
