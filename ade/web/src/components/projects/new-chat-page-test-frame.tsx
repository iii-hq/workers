/** The palette around a pane's question, as `PaletteHost` puts it, for tests. */
import { useEffect, useState } from 'react'
import { CommandPalette } from '@/components/CommandPalette'
import {
  dismissNewChatPage,
  useNewChatQuestion,
} from '@/lib/palette/new-chat-page'
import {
  onPaletteOpenRequest,
  type PaletteOpenRequest,
} from '@/lib/palette/open-request'
import { newChatPage } from './new-chat-page'

const readInventory = async () => ({ workers: [], functions: [], error: null })
const nothing = () => {}

export function PaletteFrame() {
  const question = useNewChatQuestion()
  const [asked, setAsked] = useState<PaletteOpenRequest | null>(null)
  useEffect(
    () =>
      onPaletteOpenRequest((request) => {
        dismissNewChatPage()
        setAsked(request)
      }),
    [],
  )
  return (
    <CommandPalette
      open={question !== null || asked !== null}
      onClose={() => {
        question?.dismiss()
        setAsked(null)
      }}
      localEntries={[]}
      onOpenWorker={nothing}
      onOpenFunction={nothing}
      readInventory={readInventory}
      page={
        question
          ? newChatPage(question)
          : asked?.page
            ? {
                label: asked.page,
                onEscape: nothing,
                content: (
                  <button type="button" data-page-back onClick={asked.onBack} />
                ),
              }
            : null
      }
    />
  )
}
