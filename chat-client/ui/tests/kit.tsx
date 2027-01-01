/** The console's parts as plain elements, for tests that draw parts of the page: what they look like is the console's. */

import { componentNames } from '@iii-dev/console-ui/component-names'
import type { ReactNode } from 'react'

type Props = Record<string, unknown> & { children?: ReactNode }
const none = () => null
const bare = ({ children }: Props) => <div>{children}</div>
const button = ({ variant: _, size: __, label, ...props }: Props) => (
  <button aria-label={label as string} type="button" {...props} />
)
const input = ({ onChange, ...props }: Props & { onChange?: (value: string) => void }) => (
  <input {...props} onChange={(e) => onChange?.(e.target.value)} />
)

export const kit: Record<string, unknown> = {
  ...Object.fromEntries(componentNames.map((name) => [name, none])),
  uiClasses: {},
  useConfirm: () => ({ confirm: async () => true, dialog: null }),
  Dialog: bare,
  DialogContent: bare,
  DialogTitle: bare,
  DialogDescription: bare,
  Button: button,
  IconButton: button,
  Input: input,
  StatusPanel: ({ headline }: Props) => <p role="alert">{headline as ReactNode}</p>,
  SettingsList: bare,
  SettingsField: ({ label, renderControl }: Props) => (
    <div>
      <span>{label as ReactNode}</span>
      {(renderControl as (control: object) => ReactNode)({ id: 'control' })}
    </div>
  ),
  Checkbox: ({ label, ...props }: Props) => <input aria-label={label as string} type="checkbox" {...props} />,
}
