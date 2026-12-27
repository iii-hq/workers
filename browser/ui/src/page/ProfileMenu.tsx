/**
 * The small arrow beside "New tab": opens a tab in one of the browser's
 * profiles, and leads to where they are managed. `+` itself opens a tab in the
 * default one.
 */

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
} from '@iii-dev/console-ui'
import { ChevronDown } from '@iii-workers/icons'
import type { BrowserProfile } from '../lib/profiles'

export interface ProfileMenuProps {
  profiles: readonly BrowserProfile[]
  disabled: boolean
  onOpenIn: (profileId: string) => void
  onManage: () => void
  /** The menu opens: the list may have changed in another window. */
  onOpened: () => void
}

export function ProfileMenu({ profiles, disabled, onOpenIn, onManage, onOpened }: ProfileMenuProps) {
  return (
    <DropdownMenu
      modal={false}
      onOpenChange={(open) => {
        if (open) onOpened()
      }}
    >
      <DropdownMenuTrigger asChild>
        <IconButton
          label="new tab in a profile"
          tooltip="New tab in a profile"
          className="br-ui-tab-new br-ui-tab-new-in"
          disabled={disabled}
        >
          <ChevronDown size={16} aria-hidden />
        </IconButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" sideOffset={6} className="br-ui-menu">
        {profiles.map((profile) => (
          <DropdownMenuItem key={profile.id} onSelect={() => onOpenIn(profile.id)}>
            <span className="br-ui-profile-name" dir="auto">
              {profile.name}
            </span>
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={onManage}>Manage profiles…</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
