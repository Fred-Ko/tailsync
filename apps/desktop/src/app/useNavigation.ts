import { useCallback, useState } from 'react'

export type View =
  | 'home'
  | 'add'
  | 'details'
  | 'files'
  | 'edit'
  | 'folderSettings'
  | 'selection'
  | 'limits'
  | 'share'
  | 'devices'
  | 'device'
  | 'identity'
  | 'requests'
  | 'history'
  | 'conflicts'
  | 'review'
  | 'traffic'
  | 'queue'
  | 'network'
  | 'settings'
  | 'theme'
  | 'alerts'
  | 'about'
export type Route = {
  view: View
  name?: string
  device?: string
  port?: number
  path?: string
  inFolder?: boolean
  focusSearch?: boolean
  message?: string
}
export function isFolderView(route: Route) {
  switch (route.view) {
    case 'details':
    case 'files':
    case 'queue':
      return true
    case 'history':
    case 'conflicts':
    case 'folderSettings':
      return route.inFolder === true
    default:
      return false
  }
}

const root: Route = { view: 'home' }

export function useNavigation(fail: (message: string) => void, initial: Route = root) {
  const [stack, setStack] = useState<Route[]>([initial])
  const route = stack.at(-1) ?? root
  const go = useCallback(
    (view: View, options: Omit<Route, 'view'> = {}, replace = false) => {
      fail('')
      setStack((previous) => {
        const next = { view, ...options }
        if (view === 'home') return [next]
        const history = replace ? previous.slice(0, -1) : previous
        const current = history.at(-1)
        if (
          current &&
          current.view === view &&
          isFolderView(current) === isFolderView(next) &&
          current.name === next.name &&
          current.device === next.device &&
          current.port === next.port &&
          current.path === next.path &&
          current.message === next.message
        )
          return history
        return [...history.slice(-20), next]
      })
    },
    [fail],
  )
  const back = useCallback(() => {
    fail('')
    setStack((previous) => (previous.length > 1 ? previous.slice(0, -1) : [root]))
  }, [fail])
  return { route, go, back }
}
export type Navigation = ReturnType<typeof useNavigation>
