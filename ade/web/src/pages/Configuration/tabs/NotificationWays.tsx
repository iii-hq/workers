import { Fragment } from 'react'
import { Button } from '@/components/shadcn/button'
import { Switch } from '@/components/shadcn/switch'
import { useNotificationWays } from '@/hooks/use-notification-ways'
import { timeZone } from '@/lib/notices/phone'
import {
  NOT_SAVED,
  type Quiet,
  sameWay,
  setQuiet,
  setTitles,
  setWay,
  testWay,
  type Ways,
} from '@/lib/notices/ways'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR as A } from '../lib/general-settings-index'
import { NIGHT, QuietTimes } from './PhoneNoticeRows'

const DELIVERY = {
  sent: 'It should have rung just now',
  'test-refused': 'It did not take the message.',
  refused:
    'It did not take the message. Nothing else goes there before it does.',
  unknown: 'Nobody can say whether it arrived.',
}
const TITLES = 'Show titles there'
const EXCEPTION = 'Questions and approvals still get through'
const NEEDS_YOU = 'needs-you'

export function NotificationWays() {
  const { value, result, busy, failed, save } = useNotificationWays()
  const { offered = [], on, quiet } = value ?? {}
  // A disconnected worker can still be the saved choice. Let it be switched off.
  const missing = on && !offered.some((way) => sameWay(way, on))
  const ways = on && missing ? [on, ...offered] : offered
  const empty = value && !offered.length

  return (
    <SettingsSection
      id={A.notificationWays}
      title="Away from the ADE"
      description={
        failed ? (
          <span role="alert">{NOT_SAVED}</span>
        ) : empty ? (
          'No worker here can reach your phone.'
        ) : undefined
      }
    >
      {ways.length || quiet ? (
        <SettingsList>
          {ways.map((way) => {
            const active = sameWay(way, on)
            return (
              <Fragment
                key={JSON.stringify([
                  way.namespace,
                  way.worker,
                  way.function_id,
                ])}
              >
                <SettingsRow
                  id={active ? A.wayTest : undefined}
                  label={<bdi>{way.name}</bdi>}
                  description={
                    <>
                      from the worker <bdi>{way.worker}</bdi> ·{' '}
                      <bdi>{way.function_id}</bdi>
                      {active && result ? (
                        <span className="block" role="status">
                          {DELIVERY[result]}
                        </span>
                      ) : null}
                    </>
                  }
                  layout={active ? 'auto' : 'inline'}
                  control={
                    <Switch
                      aria-label={way.name}
                      checked={active}
                      disabled={busy}
                      onCheckedChange={(checked) =>
                        void save(() => setWay(checked ? way : undefined), {
                          way,
                        })
                      }
                    />
                  }
                  action={
                    active && on ? (
                      <Button
                        type="button"
                        variant="outline"
                        disabled={busy}
                        onClick={() =>
                          void save(testWay, { way: on, test: true })
                        }
                      >
                        Send a test
                      </Button>
                    ) : undefined
                  }
                />
                {active && on && !way.fixed_words ? (
                  <SettingsRow
                    id={A.wayTitles}
                    label={TITLES}
                    description="An agent may have written them. They lie on that service's server, and a locked phone may show them."
                    layout="inline"
                    control={
                      <Switch
                        aria-label={TITLES}
                        checked={on.titles}
                        disabled={busy || missing}
                        onCheckedChange={(checked) =>
                          void save(() => setTitles(on, checked), { way: on })
                        }
                      />
                    }
                  />
                ) : null}
              </Fragment>
            )
          })}
          <WayQuietHours quiet={quiet} busy={busy} save={save} />
        </SettingsList>
      ) : null}
    </SettingsSection>
  )
}

function WayQuietHours({
  quiet,
  busy,
  save,
}: {
  quiet?: Quiet
  busy: boolean
  save: (write: () => Promise<Ways>) => Promise<void>
}) {
  const change = (next?: Quiet) => void save(() => setQuiet(next))
  return (
    <>
      <SettingsRow
        id={A.wayQuiet}
        label="Quiet hours"
        description={quiet?.time_zone}
        control={
          <span className="flex flex-wrap items-center gap-2 text-sm">
            {quiet ? (
              <QuietTimes
                label="Away quiet"
                quiet={quiet}
                readOnly={busy}
                save={(times) => change({ ...times, but: quiet.but })}
              />
            ) : null}
            <Switch
              aria-label="Quiet hours"
              checked={!!quiet}
              disabled={busy}
              onCheckedChange={(checked) =>
                change(
                  checked
                    ? { ...NIGHT, time_zone: timeZone(), but: [] }
                    : undefined,
                )
              }
            />
          </span>
        }
      />
      {quiet ? (
        <SettingsRow
          id={A.wayNeedsYou}
          label={EXCEPTION}
          layout="inline"
          control={
            <Switch
              aria-label={EXCEPTION}
              checked={quiet.but.includes(NEEDS_YOU)}
              disabled={busy}
              onCheckedChange={(checked) =>
                change({
                  ...quiet,
                  but: checked
                    ? [...quiet.but, NEEDS_YOU]
                    : quiet.but.filter((topic) => topic !== NEEDS_YOU),
                })
              }
            />
          }
        />
      ) : null}
    </>
  )
}
