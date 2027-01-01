import { useHomeAddress } from '@/components/engine/EngineHost'
import { EngineGlyph, useEngineChoices } from '@/components/engine/EngineList'
import { engineUi } from '@/components/engine/engine-ui'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { engineDisplay } from '@/components/workspace/EngineIndicator'
import { bootEngineId } from '@/lib/engine-storage'
import { engineKind } from '@/lib/engines'

/**
 * Which machine a new chat runs on, at the head of the row under its box. As
 * in T3 Code it is only there when there is more than one to be on.
 */
export function NewChatMachine() {
  const choices = useEngineChoices()
  const here = choices.find((choice) => choice.id === bootEngineId())
  const several = choices.length > 1
  const home = useHomeAddress(several && here?.home === true)
  if (!here || !several) return null
  // The one this page came from goes by its address, as in the header.
  const name = here.home && home ? engineDisplay(home).name : here.name
  const kind = here.home && home ? engineKind(home) : here.kind
  return (
    <ComposerPill
      data-new-chat-machine=""
      onClick={engineUi.openList}
      aria-label={`Machine: ${name}. Switch machine`}
    >
      <EngineGlyph kind={kind} />
      <span className="truncate">{name}</span>
    </ComposerPill>
  )
}
