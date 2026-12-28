import { useFolderRemoval } from '../folders/RemoveFolder'
import { useRef, useState } from 'react'
import { call, engine } from '../api'
import type { Data, Folder, Rate, Status } from '../model'
import { useActions } from './useActions'
import { isFolderView, useNavigation, type Navigation } from './useNavigation'
import { useEngine } from './useEngine'
import { usePreferences, type Preferences } from './usePreferences'
import { DesktopContext } from './workspace'
import { Chrome, Splash } from './Chrome'
import { Content } from './Content'

export function App() {
  const actions = useActions()
  const navigation = useNavigation(actions.fail)
  const prefs = usePreferences(actions.fail, navigation.route.view)
  const { data, offline, rates, refresh, scheduleRefresh } = useEngine(
    actions.fail,
    navigation.go,
    prefs.ko,
  )
  const retry = () => actions.run(() => refresh('start'))
  const reload = () =>
    actions.run(
      async () => {
        await engine('reload')
        scheduleRefresh(200)
      },
      prefs.t('새로고침을 요청했습니다.', 'Refresh requested.'),
    )
  if (!data) return <Splash t={prefs.t} error={actions.error} retry={retry} />
  return (
    <Desktop {...{ data, prefs, navigation, offline, rates, actions, refresh, retry, reload }} />
  )
}

type DesktopProps = {
  data: Data
  prefs: Preferences
  navigation: Navigation
  offline: boolean
  rates: Rate[]
  actions: ReturnType<typeof useActions>
  refresh: () => Promise<void>
  retry: () => void
  reload: () => void
}
export function Desktop({
  data,
  prefs,
  navigation,
  offline,
  rates,
  actions,
  refresh,
  retry,
  reload,
}: DesktopProps) {
  const { route } = navigation
  const searchBox = useRef<HTMLInputElement>(null)
  const [pausing, setPausing] = useState(false)
  const [frozen, freeze] = useState<Status[]>([])
  const { settings, states } = data
  const folder = route.name
    ? settings.folders.find((f) => f.name === route.name)
    : settings.folders[0]
  const current = states.find((s) => s.name === folder?.name)
  const status =
    settings.paused || folder?.policy.paused
      ? (frozen.find((s) => s.name === folder?.name) ?? current)
      : current
  const pause = async (target?: Folder) => {
    if (pausing) return
    setPausing(true)
    await actions.run(async () => {
      if (!target || settings.paused) {
        if (!settings.paused) freeze(states)
        await call('pause', { paused: !settings.paused })
      } else {
        if (!target.policy.paused)
          freeze((old) => [
            ...old.filter((s) => s.name !== target.name),
            ...states.filter((s) => s.name === target.name),
          ])
        await call('policy', {
          name: target.name,
          policy: { ...target.policy, paused: !target.policy.paused },
        })
      }
      await refresh()
    })
    setPausing(false)
  }
  const t = prefs.t
  const removal = useFolderRemoval(t, actions, navigation.go, refresh)
  const local = data.network.Self?.HostName || t('이 기기', 'This device')
  return (
    <DesktopContext.Provider
      value={{
        ...actions,
        ...removal,
        ...navigation,
        searchBox,
        searchFolder: () => {
          if (searchBox.current) {
            searchBox.current.focus()
            searchBox.current.select()
          } else if (folder) navigation.go('files', { name: folder.name, focusSearch: true })
        },
        data,
        prefs,
        offline,
        rates,
        refresh,
        retry,
        reload,
        folder,
        status,
        t,
        local,
        pause,
        pausing,
      }}
    >
      <Chrome>
        <Content
          key={
            isFolderView(route)
              ? 'folder:' + (folder?.anchor ?? folder?.name)
              : JSON.stringify(route)
          }
        />
      </Chrome>
    </DesktopContext.Provider>
  )
}
