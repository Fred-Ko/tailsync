import { createContext, useContext } from 'react'
import { uiText } from '../language'
import type { Data, Folder, Rate, Status, T } from '../model'
import type { Navigation } from './useNavigation'
import type { Preferences } from './usePreferences'
import type { useActions } from './useActions'

export type Workspace = Navigation &
  ReturnType<typeof useActions> & {
    removeFolder: (item: Folder) => Promise<void>
    removing: boolean
    searchBox: React.RefObject<HTMLInputElement | null>
    searchFolder: () => void
    data: Data
    t: T
    prefs: Preferences
    offline: boolean
    rates: Rate[]
    folder?: Folder
    status?: Status
    local: string
    refresh: () => Promise<void>
    reload: () => void
    retry: () => void
    pause: (folder?: Folder) => Promise<void>
    pausing: boolean
  }

export const DesktopContext = createContext<Workspace | null>(null)
export function useDesktop() {
  const current = useContext(DesktopContext)
  if (!current)
    throw new Error(uiText('데스크톱 상태가 준비되지 않았습니다.', 'The desktop is not ready yet.'))
  return current
}
