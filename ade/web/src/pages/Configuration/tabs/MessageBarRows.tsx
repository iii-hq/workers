import { MessageBarEditor } from '@/components/chat/MessageBarEditor'
import { Switch } from '@/components/shadcn/switch'
import { useSetInBar } from '@/hooks/use-message-bar'
import { FOLDER_ROW, keepsFolderRow, useMessageBar } from '@/lib/message-bar'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** What stands in the message box and over it, for every device. */
export function MessageBarRows() {
  const bar = useMessageBar()
  const { set, failed } = useSetInBar()
  return (
    <>
      <SettingsRow
        id={GENERAL_ANCHOR.messageBar}
        label="Message box buttons"
        description="What you take out is behind the “+”, and comes back while it isn’t at its default. The model always stays."
        control={
          <div className="w-56 max-w-full">
            <MessageBarEditor />
          </div>
        }
      />
      <SettingsRow
        id={GENERAL_ANCHOR.folderRow}
        label="Keep folder and branch above the composer"
        description={
          failed ? (
            <span role="alert">
              Couldn’t save it on the engine. It stays this way in this browser.
            </span>
          ) : (
            'They stay there after a chat has started.'
          )
        }
        control={
          <Switch
            aria-label="Keep folder and branch above the composer"
            checked={keepsFolderRow(bar)}
            onCheckedChange={(keep) => set(FOLDER_ROW, keep)}
          />
        }
      />
    </>
  )
}
