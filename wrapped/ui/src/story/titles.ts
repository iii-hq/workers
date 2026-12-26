// After T3 Code's `titles.ts`: see NOTICE.
import type { Title } from '../../../src/report/types'

export function titleName(title: Title): string {
  switch (title) {
    case 'airTrafficController':
      return 'Air Traffic Controller'
    case 'middleManager':
      return 'Middle Manager'
    case 'absenteeBoss':
      return 'Absentee Boss'
    case 'speedrunner':
      return 'Sprinter'
    case 'nightShift':
      return 'Night Shift'
    case 'openingShift':
      return 'Opening Shift'
    case 'weekendWarrior':
      return 'Weekend Shift'
    case 'freeAgent':
      return 'Free Agent'
    case 'regular':
      return 'Regular'
  }
}
