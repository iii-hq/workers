import { Cpu, HardDrive, MemoryStick } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { MiddleTruncatePath } from '@/components/ui/MiddleTruncatePath'
import {
  byteSize,
  isNearlyFull,
  type MachineLoad,
  type MachineVolume,
  usedShare,
} from '@/lib/machine-load'
import { cn } from '@/lib/utils'
import { Section, ShowMore } from './context-panel-parts'
import { Meter, TONE_TEXT } from './UsageSections'

/**
 * Processor, memory and disk of the machine this chat's engine runs on.
 * `load` is null until the worker answered; the section stands there anyway,
 * so that nothing below it moves.
 */
export function MachineLoadSection({ load }: { load: MachineLoad | null }) {
  const [open, setOpen] = useState(false)
  const cpu = load?.cpu == null ? null : Math.round(load.cpu)
  const memory = load?.memory ?? null
  const share = memory && Math.round((memory.used / memory.total) * 100)
  const volumes = load?.volumes ?? []
  const [main] = volumes
  // One that is nearly full shows without being asked for.
  const shown = open
    ? volumes
    : volumes.filter((volume) => volume === main || isNearlyFull(volume))
  const full = volumes.find(isNearlyFull)
  const brief = [
    cpu === null ? null : `Processor ${cpu}%`,
    share === null ? null : `Memory ${share}%`,
    main ? `${volumeName(main)} ${usedShare(main)}%` : null,
  ].filter(Boolean)
  return (
    <Section
      id="machine"
      label="Machine"
      brief={
        full ? (
          <span className={cn('truncate', TONE_TEXT.danger)}>
            {volumeName(full)} · {byteSize(full.available)} left
          </span>
        ) : (
          <span className="truncate text-ink-faint">{brief.join(' · ')}</span>
        )
      }
    >
      {load ? null : (
        <p className="px-3 py-1 text-xs text-ink-faint">Not read yet</p>
      )}
      {cpu === null ? null : (
        <Figure
          icon={<Cpu aria-hidden />}
          name="Processor"
          value={`${cpu}%`}
          title={
            load?.threads ? `${load.threads} logical processors` : undefined
          }
          used={cpu}
          label={`Processor, ${cpu}% busy`}
        />
      )}
      {memory && share !== null ? (
        <Figure
          icon={<MemoryStick aria-hidden />}
          name="Memory"
          value={`${byteSize(memory.used)} of ${byteSize(memory.total)}`}
          used={share}
          label={`Memory, ${share}% used`}
        />
      ) : null}
      {shown.map((volume) => {
        const name = volumeName(volume)
        const used = usedShare(volume)
        return (
          <Figure
            key={volume.mount}
            icon={<HardDrive aria-hidden />}
            name={
              name === volume.mount ? (
                <MiddleTruncatePath path={name} title={name} variant="meta" />
              ) : (
                name
              )
            }
            value={`${byteSize(volume.available)} left`}
            title={`${volume.mount}: ${byteSize(volume.used)} used, ${byteSize(volume.available)} left`}
            used={used}
            full={isNearlyFull(volume)}
            label={`${name}, ${used}% used`}
          />
        )
      })}
      <ShowMore
        hidden={volumes.length - shown.length}
        expanded={open}
        total={volumes.length}
        cap={0}
        onToggle={() => setOpen((current) => !current)}
      />
    </Section>
  )
}

/** The disk everything is on, or the mount point where that is none. */
function volumeName({ mount }: MachineVolume): string {
  return mount === '/' ? 'Disk' : mount
}

/** One figure: its name, the number at the end, always whole, and a bar. */
function Figure({
  icon,
  name,
  value,
  title,
  used,
  full = false,
  label,
}: {
  icon: ReactNode
  name: ReactNode
  value: string
  title?: string
  used: number
  full?: boolean
  label: string
}) {
  const tone = full ? 'danger' : 'normal'
  return (
    <>
      <div
        className="flex items-center gap-2 px-3 py-1 text-sm text-ink [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-ink-faint"
        title={title}
      >
        {icon}
        <span className="min-w-0 flex-1 truncate">{name}</span>
        <span className={cn('shrink-0 text-xs tabular-nums', TONE_TEXT[tone])}>
          {value}
        </span>
      </div>
      <Meter value={used} tone={tone} label={label} />
    </>
  )
}
