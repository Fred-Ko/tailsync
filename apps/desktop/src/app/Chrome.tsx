import { useState, type ReactNode } from 'react'
import {
  Activity,
  ArrowLeft,
  CircleAlert,
  Folder,
  History,
  House,
  Inbox,
  Laptop,
  Menu,
  Pause,
  Play,
  Plus,
  RefreshCw,
  Search,
  Settings,
  ShieldAlert,
  X,
} from 'lucide-react'
import type { T } from '../model'
import { AppIcon } from '../ui/kit'
import { useDesktop } from './workspace'
import { useShortcuts } from './useShortcuts'
import { closeWindow, mac, maximizeWindow, minimizeWindow, resizeWindow } from './window'
import { Sidebar } from './Sidebar'
import { isFolderView, type View } from './useNavigation'

function WindowButtons({ t }: { t: T }) {
  const [error, setError] = useState('')
  if (mac) return <div className="native" />
  return (
    <div className="lights">
      {(
        [
          [t('트레이로 숨기기', 'Hide to tray'), closeWindow],
          [t('최소화', 'Minimize'), minimizeWindow],
          [t('최대화 또는 복원', 'Maximize or restore'), maximizeWindow],
        ] as const
      ).map(([label, action]) => (
        <button
          key={label}
          aria-label={label}
          title={label}
          onClick={() => void action().catch((e) => setError(String(e)))}
        />
      ))}
      {error && (
        <div role="alert" className="toast error">
          {error}
          <button onClick={() => setError('')}>
            <X />
          </button>
        </div>
      )}
    </div>
  )
}
export function Splash({ t, error, retry }: { t: T; error: string; retry: () => void }) {
  return (
    <div className="splash">
      <header data-tauri-drag-region="" className="toolbar">
        <WindowButtons t={t} />
        TailSync
        <span />
      </header>
      <div className="center grow">
        <AppIcon size={64} />
        <h1>TailSync</h1>
        {error ? (
          <>
            <p role="alert">{error}</p>
            <button className="primary" onClick={retry}>
              {t('다시 시작', 'Retry')}
            </button>
          </>
        ) : (
          <small>{t('동기화 엔진을 시작합니다…', 'Starting sync engine…')}</small>
        )}
      </div>
    </div>
  )
}
function NavigationMenu({ close }: { close: () => void }) {
  const { go, folder, t, data } = useDesktop()
  const links: [View, string, ReactNode][] = [
    ['home', t('내 폴더', 'My folders'), <Folder key="folder" />],
    ['devices', t('내 기기', 'Devices'), <Laptop key="device" />],
    [
      'requests',
      t('받은 공유 요청', 'Incoming requests') + ' · ' + (data.settings.inbox?.length ?? 0),
      <Inbox key="inbox" />,
    ],
    ['traffic', t('전송 현황', 'Transfers'), <Activity key="activity" />],
    ['history', t('버전 기록', 'Version history'), <History key="history" />],
    ['conflicts', t('충돌', 'Conflicts'), <ShieldAlert key="conflict" />],
    ['review', t('삭제 검토', 'Deletion review'), <ShieldAlert key="review" />],
    ['settings', t('일반 설정', 'General settings'), <Settings key="settings" />],
  ]
  return (
    <>
      <button className="dismiss" aria-label={t('메뉴 닫기', 'Dismiss menu')} onClick={close} />
      <nav className="jump">
        {links.map(([view, label, icon]) => (
          <button
            key={view}
            onClick={() => {
              close()
              go(view, view === 'home' ? {} : { name: folder?.name })
            }}
          >
            {icon}
            {label}
          </button>
        ))}
      </nav>
    </>
  )
}
function Toolbar({
  toggle,
  menu,
  showMenu,
  dismiss,
}: {
  dismiss: () => void
  toggle: () => void
  menu: boolean
  showMenu: (value: boolean) => void
}) {
  const { data, t, go, route, back, folder, searchFolder, pause, pausing, reload, offline, prefs } =
    useDesktop()
  const paused = data.settings.paused
  return (
    <header className="toolbar" data-tauri-drag-region="">
      <div className="leading">
        <WindowButtons t={t} />
        <button className="icon drawer" onClick={toggle} aria-label={t('사이드바', 'Sidebar')}>
          <Menu />
        </button>
        <button
          disabled={route.view === 'home'}
          className="icon back"
          onClick={back}
          title={t('뒤로', 'Back')}
          aria-label={t('뒤로', 'Back')}
        >
          <ArrowLeft />
        </button>
        <button
          className="icon homeButton"
          aria-label={t('홈', 'Home')}
          aria-current={route.view === 'home' ? 'page' : undefined}
          aria-keyshortcuts={mac ? 'Meta+1' : 'Control+1'}
          title={t('홈', 'Home') + (mac ? ' (⌘1)' : ' (Ctrl+1)')}
          onClick={() => {
            dismiss()
            go('home')
          }}
        >
          <House />
        </button>
      </div>
      <button
        className="brand"
        aria-label={t('TailSync 메뉴', 'TailSync menu')}
        aria-expanded={menu}
        onClick={() => showMenu(!menu)}
      >
        TailSync
      </button>
      {menu && <NavigationMenu close={() => showMenu(false)} />}
      <div className="tools">
        <button title={t('폴더 추가', 'Add folder')} disabled={offline} onClick={() => go('add')}>
          <Plus />
        </button>
        <button title={t('새로고침', 'Refresh')} onClick={reload}>
          <RefreshCw />
        </button>
        <button
          title={paused ? t('모두 재개', 'Resume all') : t('모두 일시 정지', 'Pause all')}
          disabled={pausing || offline}
          onClick={() => pause()}
        >
          {paused ? <Play /> : <Pause />}
        </button>
        <button
          title={t('폴더 내 검색', 'Search folder')}
          disabled={!folder}
          onClick={searchFolder}
        >
          <Search />
        </button>
        <button
          title={t('설정', 'Settings')}
          className={prefs.updates.state.stage === 'available' ? 'accent' : ''}
          onClick={() => go('settings')}
        >
          <Settings />
        </button>
      </div>
    </header>
  )
}

export function Chrome({ children }: { children: ReactNode }) {
  const { t, error, fail, offline, retry, notice, run, route } = useDesktop()
  const [drawer, showDrawer] = useState(false)
  const [menu, showMenu] = useState(false)
  const dismiss = () => {
    showDrawer(false)
    showMenu(false)
  }
  useShortcuts(drawer || menu, dismiss)
  const detail = isFolderView(route)
  return (
    <div className={'shell' + (detail ? ' detailShell' : '')}>
      <Toolbar
        toggle={() => showDrawer(!drawer)}
        menu={menu}
        showMenu={showMenu}
        dismiss={dismiss}
      />
      {drawer && (
        <button
          className="dismiss drawer"
          onClick={() => showDrawer(false)}
          aria-label={t('사이드바 닫기', 'Close sidebar')}
        />
      )}
      <Sidebar visible={drawer} close={() => showDrawer(false)} />
      {children}
      {error || offline ? (
        <div role="alert" className="toast error">
          <CircleAlert size={17} />
          <span>{offline ? t('엔진이 중지됐습니다.', 'Engine offline.') : error}</span>
          {offline ? (
            <button onClick={retry}>{t('시작', 'Start')}</button>
          ) : (
            <button className="icon" aria-label={t('닫기', 'Close')} onClick={() => fail('')}>
              <X />
            </button>
          )}
        </div>
      ) : (
        notice && <output className="toast">{notice}</output>
      )}
      {!mac && (
        <span
          className="resize"
          aria-hidden="true"
          onMouseDown={(event) => {
            if (event.button === 0) void run(resizeWindow)
          }}
        />
      )}
    </div>
  )
}
