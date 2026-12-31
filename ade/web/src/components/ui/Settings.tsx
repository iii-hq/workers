import uiClasses from '@iii-dev/console-ui/ui-classes'
import * as React from 'react'
import {
  FieldDescription,
  FieldError,
  FieldLabel,
} from '@/components/shadcn/field'
import { part } from '@/lib/parts'
import { cn } from '@/lib/utils'

function hasContent(value: React.ReactNode): boolean {
  return React.Children.toArray(value).length > 0
}

export interface SettingsSectionProps
  extends Omit<React.HTMLAttributes<HTMLElement>, 'title'> {
  title?: React.ReactNode
  description?: React.ReactNode
  action?: React.ReactNode
}

/** A titled settings group with an optional section-level action. */
export const SettingsSection = React.forwardRef<
  HTMLElement,
  SettingsSectionProps
>(
  (
    {
      className,
      title,
      description,
      action,
      children,
      'aria-labelledby': ariaLabelledBy,
      'aria-describedby': ariaDescribedBy,
      ...props
    },
    ref,
  ) => {
    const generatedId = React.useId()
    const titleId = `${generatedId}-title`
    const descriptionId = `${generatedId}-description`
    const hasTitle = hasContent(title)
    const hasDescription = hasContent(description)
    const hasAction = hasContent(action)
    const hasHeader = hasTitle || hasDescription || hasAction

    return (
      <section
        ref={ref}
        aria-labelledby={ariaLabelledBy ?? (hasTitle ? titleId : undefined)}
        aria-describedby={
          ariaDescribedBy ?? (hasDescription ? descriptionId : undefined)
        }
        {...part('settings.section')}
        className={cn(uiClasses.settingsSection, className)}
        {...props}
      >
        {hasHeader ? (
          <div className={uiClasses.settingsSectionHeader}>
            <div className={uiClasses.settingsSectionCopy}>
              {hasTitle ? (
                <h2
                  id={titleId}
                  {...part('settings.section-title')}
                  className={uiClasses.settingsSectionTitle}
                >
                  {title}
                </h2>
              ) : null}
              {hasDescription ? (
                <p
                  id={descriptionId}
                  {...part('settings.section-description')}
                  className={uiClasses.settingsSectionDescription}
                >
                  {description}
                </p>
              ) : null}
            </div>
            {hasAction ? (
              <div className={uiClasses.settingsSectionAction}>{action}</div>
            ) : null}
          </div>
        ) : null}
        {children}
      </section>
    )
  },
)
SettingsSection.displayName = 'SettingsSection'

export const SettingsList = React.forwardRef<
  HTMLDivElement,
  React.HTMLAttributes<HTMLDivElement>
>(({ className, role = 'list', ...props }, ref) => (
  <div
    ref={ref}
    role={role}
    {...part('settings.list')}
    className={cn(uiClasses.settingsList, className)}
    {...props}
  />
))
SettingsList.displayName = 'SettingsList'

export type SettingsRowLayout = 'auto' | 'inline' | 'stacked'

export interface SettingsRowProps
  extends Omit<React.HTMLAttributes<HTMLDivElement>, 'children'> {
  label: React.ReactNode
  description?: React.ReactNode
  meta?: React.ReactNode
  /** Primary interactive or value control on the trailing edge. */
  control?: React.ReactNode
  /** Optional secondary action, composed after `control`. */
  action?: React.ReactNode
  /** `auto` stacks the trailing slot in narrow containers. */
  layout?: SettingsRowLayout
}

/** A key/value settings row with a responsive trailing control/action slot. */
export const SettingsRow = React.forwardRef<HTMLDivElement, SettingsRowProps>(
  (
    {
      className,
      label,
      description,
      meta,
      control,
      action,
      layout = 'auto',
      role = 'listitem',
      ...props
    },
    ref,
  ) => {
    const hasControl = hasContent(control)
    const hasAction = hasContent(action)
    const hasTrailing = hasControl || hasAction

    return (
      <div
        ref={ref}
        role={role}
        data-layout={layout}
        data-has-trailing={hasTrailing || undefined}
        {...part('settings.row')}
        className={cn(uiClasses.settingsRow, className)}
        {...props}
      >
        <div className={uiClasses.settingsRowInner}>
          <div className={uiClasses.settingsRowCopy}>
            <div
              {...part('settings.label')}
              className={uiClasses.settingsRowLabel}
            >
              {label}
            </div>
            {hasContent(description) ? (
              <div
                {...part('settings.description')}
                className={uiClasses.settingsRowDescription}
              >
                {description}
              </div>
            ) : null}
            {hasContent(meta) ? (
              <div className={uiClasses.settingsRowMeta}>{meta}</div>
            ) : null}
          </div>
          {hasTrailing ? (
            <div
              {...part('settings.control')}
              className={uiClasses.settingsRowControl}
            >
              {hasControl ? control : null}
              {hasAction ? action : null}
            </div>
          ) : null}
        </div>
      </div>
    )
  },
)
SettingsRow.displayName = 'SettingsRow'

export interface SettingsFieldControlProps {
  id: string
  name?: string
  'data-field'?: string
  'aria-invalid'?: true
  'aria-describedby'?: string
}

export type SettingsFieldControlSize = 'fit' | 'compact' | 'default' | 'full'

export interface SettingsFieldProps
  extends Omit<SettingsRowProps, 'label' | 'description' | 'meta' | 'control'> {
  id?: string
  name?: string
  /** Stable configuration path used by global-settings deep links. */
  field?: string
  label: React.ReactNode
  description?: React.ReactNode
  meta?: React.ReactNode
  error?: React.ReactNode
  controlSize?: SettingsFieldControlSize
  renderControl: (props: SettingsFieldControlProps) => React.ReactNode
}

const settingsFieldWidths: Record<SettingsFieldControlSize, string> = {
  // The row is its own container: stacked under 30rem (ui-recipes.css).
  fit: 'w-full @[30rem]:w-auto',
  compact: 'w-full @[30rem]:w-32',
  default: 'w-full @[30rem]:w-80',
  full: 'w-full',
}

/** Label and guidance read at the row recipe's size, not their own. */
const INHERIT_TYPE = 'text-[length:inherit] leading-[inherit]'

/** The control slot: a switch or checkbox is never stretched to its width. */
// Written out whole: Tailwind finds class names by reading the source.
const FIELD_CONTROL =
  'min-w-0 [&>*]:max-w-full [&>*:not([role=switch],input[type=checkbox],[data-standalone])]:w-full'
const FITS_INTRINSIC_CONTROL =
  'has-[>[role=switch],>input[type=checkbox],>[data-standalone]]:w-auto'

/**
 * A labelled SettingsRow that owns IDs, validation associations, deep-link
 * metadata, and standard control widths. The render prop works for Input,
 * Select, Switch, and domain-specific controls without duplicating ARIA glue.
 */
export const SettingsField = React.forwardRef<
  HTMLDivElement,
  SettingsFieldProps
>(
  (
    {
      id,
      name,
      field,
      label,
      description,
      meta,
      error,
      controlSize = 'default',
      renderControl,
      ...props
    },
    ref,
  ) => {
    const generatedId = React.useId()
    const controlId = id ?? `${generatedId}-control`
    const hasDescription = hasContent(description)
    const hasMeta = hasContent(meta)
    const hasError = hasContent(error)
    const descriptionId = hasDescription
      ? `${generatedId}-description`
      : undefined
    const errorId = hasError ? `${generatedId}-error` : undefined
    const describedBy =
      [descriptionId, errorId].filter(Boolean).join(' ') || undefined

    return (
      <SettingsRow
        ref={ref}
        // The row recipe owns the type scale (the settings page reads it at
        // 16/14px, worker pages at their own): the field's label and
        // guidance inherit it rather than set their own sizes, so a worker
        // form built on SettingsField reads like every other settings row.
        label={
          <FieldLabel htmlFor={controlId} className={INHERIT_TYPE}>
            {label}
          </FieldLabel>
        }
        description={
          hasDescription ? (
            <FieldDescription id={descriptionId} className={INHERIT_TYPE}>
              {description}
            </FieldDescription>
          ) : undefined
        }
        meta={
          hasMeta || hasError ? (
            <div className="flex flex-col items-start gap-0.5">
              {hasMeta ? meta : null}
              {hasError ? (
                <FieldError id={errorId} className="text-xs">
                  {error}
                </FieldError>
              ) : null}
            </div>
          ) : undefined
        }
        control={
          <div
            data-settings-field-control
            className={cn(
              // A switch or checkbox keeps its own size at every width and
              // whatever `controlSize` says: stretched, it is a long pill
              // with the knob stranded at one end.
              FIELD_CONTROL,
              settingsFieldWidths[controlSize],
              FITS_INTRINSIC_CONTROL,
            )}
          >
            {renderControl({
              id: controlId,
              name: name ?? field,
              'data-field': field,
              'aria-invalid': hasError ? true : undefined,
              'aria-describedby': describedBy,
            })}
          </div>
        }
        {...props}
      />
    )
  },
)
SettingsField.displayName = 'SettingsField'
