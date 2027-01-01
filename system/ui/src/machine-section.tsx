/**
 * "Machine" in a chat's Context panel: processor, memory and disk of the
 * machine the engine runs on. Off until the person ticks it. The console
 * draws the header from `setSummary`.
 */

import type { ContextSectionProps, Host } from '@iii-dev/console-ui'
import uiClasses from '@iii-dev/console-ui/ui-classes'
import { ChevronDown, Cpu, HardDrive, MemoryStick } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { byteSize, type MachineVolume, usedShare } from './machine-load'
import { useMachineLoad } from './use-machine-load'

/** Adds the section where the console has the slot; `undefined` on an older console. */
export function registerMachineSection(host: Host): (() => void) | undefined {
  return host.chat?.registerContextSection?.({
    id: 'system-machine',
    title: 'Machine',
    // After the panel's own Limits and Context window.
    order: 1130,
    offAtFirst: true,
    render: (props) => <MachineSection {...props} iii={host.iii} />,
  })
}

export function MachineSection({
  iii,
  active,
  setSummary,
}: Pick<ContextSectionProps, 'active' | 'setSummary'> & { iii: Host['iii'] }) {
  // Folded too: the header has the figures.
  const load = useMachineLoad(iii, active)
  const [expanded, setExpanded] = useState(false)
  const cpu = load?.cpu == null ? null : Math.round(load.cpu)
  const memory = load?.memory ?? null
  const share = memory && Math.round((memory.used / memory.total) * 100)
  const volumes = load?.volumes ?? []
  const [main] = volumes
  // One that is nearly full shows without being asked for.
  const always = volumes.filter((volume) => volume === main || volume.level !== 'ok')
  const hidden = volumes.length - always.length
  const full =
    volumes.find(({ level }) => level === 'critical') ??
    volumes.find(({ level }) => level === 'warning')
  const brief = full
    ? `${volumeName(full)} · ${byteSize(full.available)} left`
    : [
        cpu === null ? null : `Processor ${cpu}%`,
        share === null ? null : `Memory ${share}%`,
        main ? `${volumeName(main)} ${usedShare(main)}%` : null,
      ]
        .filter(Boolean)
        .join(' · ')
  const tone = full && (full.level === 'critical' ? 'alert' : 'warn')
  useEffect(() => {
    setSummary({ brief: brief || undefined, tone })
  }, [setSummary, brief, tone])

  // It stands there without an answer too, so that nothing below it moves.
  if (!load) return <p className="sys-note">No figures right now</p>
  return (
    <>
      {cpu === null ? null : (
        <Figure
          icon={<Cpu aria-hidden />}
          name="Processor"
          value={`${cpu}%`}
          title={load.threads ? `${load.threads} logical processors` : undefined}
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
      {(expanded ? volumes : always).map((volume) => {
        const name = volumeName(volume)
        const used = usedShare(volume)
        return (
          <Figure
            key={volume.mount}
            icon={<HardDrive aria-hidden />}
            name={name}
            value={`${byteSize(volume.available)} left`}
            title={`${volume.mount}: ${byteSize(volume.used)} used, ${byteSize(volume.available)} left`}
            used={used}
            level={volume.level}
            label={`${name}, ${used}% used`}
          />
        )
      })}
      {hidden > 0 ? (
        <button
          type="button"
          className={uiClasses.treeItem}
          aria-expanded={expanded}
          onClick={() => setExpanded((current) => !current)}
        >
          <span className={uiClasses.treeItemIcon} />
          <span className={`${uiClasses.treeItemLabel} sys-more`}>{expanded ? 'Show less' : `Show ${hidden} more`}</span>
          <span className={uiClasses.treeItemTrailing}>
            <ChevronDown aria-hidden className={expanded ? 'sys-caret sys-open' : 'sys-caret'} />
          </span>
        </button>
      ) : null}
    </>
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
  level = 'ok',
  label,
}: {
  icon: ReactNode
  name: string
  value: string
  title?: string
  used: number
  level?: MachineVolume['level']
  label: string
}) {
  return (
    <div className="sys-figure" data-level={level} title={title}>
      {icon}
      <span className="sys-name">{name}</span>
      <span className="sys-value">{value}</span>
      <div
        className="sys-meter"
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={used}
      >
        <div style={{ width: `${Math.min(100, Math.max(1, used))}%` }} />
      </div>
    </div>
  )
}
