/**
 * The iii-cloud worker's native app for the iii app: every environment of
 * every project at once. What needs the person, everybody's day, which
 * version is where, and one environment at a moment. Published by
 * src/native_ui.rs as iii-cloud/native.js; it needs catalogue 6 (`Text.size`,
 * `Button.hold`, `Chart.zeros`, `iii.chat`).
 *
 * It reads iii cloud through `iii-cloud::api`, as the web page does, and
 * never asks for the project that page has in use nor changes it. The host
 * writes every time: the script carries epoch milliseconds.
 */

import { defineApp } from '@iii-dev/native-ui'
import { ActivityPage } from './pages/activity'
import { AgentPage } from './pages/agent'
import { AgentsPage } from './pages/agents'
import { BackPage } from './pages/back'
import { CodePage } from './pages/code'
import { ComputersPage, NewComputerPage } from './pages/computers'
import { ConfigPage } from './pages/config'
import { DataPage, StorePage } from './pages/data'
import { DayPage } from './pages/day'
import { DeployPage } from './pages/deploy'
import { EnvPage } from './pages/env'
import { NeedsPage } from './pages/home'
import { LogsPage } from './pages/logs'
import { RequestPage } from './pages/logs-request'
import { MachinePage, MachinesPage } from './pages/machines'
import { NewPage } from './pages/new'
import { RootPage } from './pages/root'
import { DomainsPage, SettingsPage } from './pages/settings'
import { SpeedPage } from './pages/speed'
import { UpPage } from './pages/up'
import { ValuesPage } from './pages/values'
import { VersionsPage } from './pages/versions'
import { WeekPage } from './pages/week'
import { screen } from './ui/parts'
import { widgets } from './widgets'

defineApp({
  catalog: 6,
  pages: {
    root: screen(RootPage),
    needs: screen(NeedsPage),
    week: screen(WeekPage),
    env: screen(EnvPage),
    logs: screen(LogsPage),
    request: screen(RequestPage),
    values: screen(ValuesPage),
    config: screen(ConfigPage),
    machines: screen(MachinesPage),
    machine: screen(MachinePage),
    speed: screen(SpeedPage),
    data: screen(DataPage),
    store: screen(StorePage),
    settings: screen(SettingsPage),
    domains: screen(DomainsPage),
    deploy: screen(DeployPage),
    back: screen(BackPage),
    up: screen(UpPage),
    new: screen(NewPage),
    activity: screen(ActivityPage),
    computers: screen(ComputersPage),
    'computer-new': { component: screen(NewComputerPage), modal: true },
    agent: screen(AgentPage),
    agents: screen(AgentsPage),
    day: screen(DayPage),
    versions: screen(VersionsPage),
    code: { component: screen(CodePage), modal: true },
  },
  widgets,
})
