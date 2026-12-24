import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { invoke } from '@tauri-apps/api/core'
import {
  Activity,
  Check,
  ChevronLeft,
  CircleAlert,
  History,
  Settings,
  TriangleAlert,
  X,
} from 'lucide-react'
import { listen } from '@tauri-apps/api/event'
import { InvitationBanner, Requests } from './Requests'
import { version } from '../package.json'
import { FolderEditor } from './FolderEditor'
import { Hub, Identity, DeviceDetails } from './Hub'
import { Network, Timeline, Transfers } from './Panels'
import { confirmAction } from './confirm'
import {
  call,
  engine,
  hubState,
  totals,
  sample,
  type Data,
  type Rate,
  type Tab,
  type T,
  type Editor,
  type View,
} from './model'
import './style.css'

type Page = View | 'device'
const themeOptions = ['system', 'dark', 'light'] as const
const mac = /Macintosh/.test(navigator.userAgent)
document.documentElement.dataset.platform = mac ? 'mac' : 'desktop'
const initialTheme =
  localStorage.getItem('theme') || (/Linux/.test(navigator.userAgent) ? 'dark' : 'system')
const closeWindow = () => getCurrentWindow().hide()
function IconButton({
  title,
  children,
  onClick,
  marked = false,
}: {
  title: string
  children: ReactNode
  onClick: () => void
  marked?: boolean
}) {
  return (
    <button
      className={'icon' + (marked ? ' marked' : '')}
      onClick={onClick}
      title={title}
      aria-label={title}
    >
      {children}
    </button>
  )
}
function App() {
  const [data, setData] = useState<Data>(),
    [rates, plot] = useState<Rate[]>([])
  const [error, fail] = useState(''),
    [offline, disconnect] = useState(false),
    [notice, say] = useState('')
  const [ko, lang] = useState(localStorage.getItem('lang') !== 'en'),
    [theme, appearance] = useState(initialTheme)
  const t: T = (k, e) => (ko ? k : e)
  const [autostart, auto] = useState<boolean>(),
    [port, changePort] = useState<number>()
  const [channel, setChannel] = useState(false),
    [updateVersion, setUpdate] = useState(''),
    [autoUpdate, setAutoUpdate] = useState(localStorage.getItem('checkUpdates') === 'yes')
  const [tab, setTab] = useState<Tab>('folders'),
    [page, navigate] = useState<Page>('home'),
    [editor, edit] = useState<Editor>()
  const [device, select] = useState(''),
    [networkPort, setNetworkPort] = useState<number>(),
    [historyFolder, selectHistory] = useState(''),
    [conflicts, filter] = useState(false)
  const snapshot = useRef('')
  const last = useRef<{ data: Data; at: number } | undefined>(undefined),
    polling = useRef(false),
    section = useRef<HTMLDivElement>(null)
  const run = async (fn: () => Promise<unknown>, message = '') => {
    fail('')
    try {
      await fn()
      if (message) say(message)
    } catch (e) {
      fail(String(e))
    }
  }
  const refresh = useCallback(async (start = false) => {
    if (polling.current) return
    polling.current = true
    try {
      const d = start ? await call<Data>('start') : await engine<Data>('status')
      const now = performance.now()
      if (!last.current || now - last.current.at >= 800) {
        const rate = sample(last.current?.data, d, now - (last.current?.at ?? 0))
        plot((old) => {
          if (!rate.up && !rate.down && !old.some((r) => r.up || r.down)) return old
          return [...old.slice(-59), rate]
        })
        last.current = { data: d, at: now }
      }
      // Avoid rebuilding every folder row and QR during identical idle polls.
      const next = JSON.stringify(d)
      if (next !== snapshot.current) {
        snapshot.current = next
        setData(d)
      }
      disconnect(false)
      changePort((p) => p ?? d.settings.port)
    } catch (e) {
      disconnect(true)
      fail(String(e))
    } finally {
      polling.current = false
    }
  }, [])
  const go = (view: Page) => {
    fail('')
    if (view !== 'device' && view !== 'network') {
      select('')
      setNetworkPort(undefined)
    }
    navigate(view)
  }
  const home = (next: Tab = tab) => {
    setTab(next)
    go('home')
  }
  const back = () => {
    if (page === 'network' && device) go('device')
    else {
      select('')
      home()
    }
  }
  const history = (name = '', onlyConflicts = false) => {
    edit(undefined)
    selectHistory(name)
    filter(onlyConflicts)
    go('history')
  }
  const reload = () =>
    run(
      async () => {
        await engine('reload')
        setTimeout(refresh, 350)
      },
      t('새로고침을 요청했습니다.', 'Refresh requested.'),
    )
  const command = (type: string, params: Record<string, unknown>, msg = '') =>
    run(async () => {
      await call(type, params)
      setTimeout(refresh, 250)
    }, msg)
  const startAtLogin = (value: boolean) =>
    run(async () => auto(await call<boolean>('autostart', { enable: value })))
  const copied = notice === t('기기 지문을 복사했습니다.', 'Fingerprint copied.')
  const doCopy = () =>
    run(
      async () => {
        if (!data) return
        try {
          await navigator.clipboard.writeText(data.identity)
        } catch {
          const buffer = document.createElement('textarea')
          buffer.value = data.identity
          buffer.className = 'clipboard'
          document.body.append(buffer)
          buffer.select()
          try {
            if (!document.execCommand('copy'))
              throw new Error(
                t('지문을 선택해 직접 복사하세요.', 'Select and copy the fingerprint manually.'),
              )
          } finally {
            buffer.remove()
          }
        }
      },
      t('기기 지문을 복사했습니다.', 'Fingerprint copied.'),
    )
  useEffect(() => {
    void refresh(true)
    call<boolean>('channel')
      .then(setChannel)
      .catch(() => {})
    call<boolean>('autostart')
      .then(auto)
      .catch(() => auto(undefined))
    const timer = setInterval(() => {
      if (!document.hidden) void refresh()
    }, 1000)
    const wake = () => {
      if (!document.hidden) void refresh()
    }
    const incoming = listen('share-arrived', () => {
      void refresh()
    })
    const inbox = listen('share-inbox', () => {
      void refresh()
      if (!document.querySelector('dialog[open]')) navigate('requests')
    })
    document.addEventListener('visibilitychange', wake)
    return () => {
      clearInterval(timer)
      void incoming.then((stop) => stop())
      void inbox.then((stop) => stop())
      document.removeEventListener('visibilitychange', wake)
    }
  }, [refresh])
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (document.querySelector('dialog[open]')) {
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'r') e.preventDefault()
        return
      }
      if (e.key === 'Escape') {
        if (page !== 'home') back()
        else if (error) fail('')
        else void closeWindow()
        return
      }
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return
      switch (e.key.toLowerCase()) {
        case '1':
          home('folders')
          break
        case '2':
          home('devices')
          break
        case ',':
          go('settings')
          break
        case 'i':
          go('requests')
          break
        case 'n':
          if (data && !offline) edit({})
          break
        case 't':
          go('traffic')
          break
        case 'r':
          reload()
          break
        case 'w':
          void closeWindow()
          break
        default:
          return
      }
      e.preventDefault()
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  })
  useEffect(() => {
    section.current?.scrollTo(0, 0)
  }, [page, tab])
  useEffect(() => {
    localStorage.setItem('checkUpdates', autoUpdate ? 'yes' : 'no')
    if (channel && autoUpdate) {
      const check = () =>
        invoke<string | null>('update', { install: false })
          .then((v) => setUpdate(v || ''))
          .catch((e) => fail(String(e)))
      void check()
      const timer = setInterval(check, 86400000)
      return () => clearInterval(timer)
    }
  }, [channel, autoUpdate])
  useEffect(() => {
    void call('locale', { ko }).catch(() => {})
    document.documentElement.lang = ko ? 'ko' : 'en'
    localStorage.setItem('lang', ko ? 'ko' : 'en')
  }, [ko])
  useEffect(() => {
    const media = matchMedia('(prefers-color-scheme: dark)')
    const apply = () => {
      document.documentElement.dataset.theme =
        theme === 'system' ? (media.matches ? 'dark' : 'light') : theme
    }
    apply()
    localStorage.setItem('theme', theme)
    media.addEventListener('change', apply)
    return () => media.removeEventListener('change', apply)
  }, [theme])
  useEffect(() => {
    if (notice) {
      const timer = setTimeout(() => say(''), 2400)
      return () => clearTimeout(timer)
    }
  }, [notice])

  const close = mac ? null : (
    <IconButton title={t('트레이로 숨기기', 'Hide to tray')} onClick={() => void closeWindow()}>
      <X />
    </IconButton>
  )
  if (!data)
    return (
      <div className="shell">
        <header data-tauri-drag-region="" className="bar">
          <span />
          {close}
        </header>
        <div className="splash">
          <img src="/mark.svg" width="66" />
          <h1>TailSync</h1>
          {error ? (
            <>
              <p>{error}</p>
              <button onClick={() => refresh(true)}>{t('다시 시작', 'Retry')}</button>
            </>
          ) : (
            <p>{t('동기화 엔진을 시작합니다…', 'Starting sync engine…')}</p>
          )}
        </div>
      </div>
    )

  const stats = totals(data),
    state = hubState(t, data, offline)
  const chosen = Object.values(data.network.Peer ?? {}).find((d) => d.ID === device)
  const showStatus = () => {
    if (state.view === 'conflicts')
      history(data.states.find((s) => s.summary.conflicts)?.name, true)
    else if (state.view === 'folders') {
      home('folders')
      const idx = data.states.findIndex((s) => s.summary.review || s.error)
      requestAnimationFrame(() =>
        section.current?.querySelectorAll('.entry')[idx]?.scrollIntoView({ block: 'nearest' }),
      )
    } else go(state.view)
  }
  const title = {
    requests: t('받은 공유 요청', 'Incoming requests'),
    home: 'TailSync',
    traffic: t('전송 현황', 'Transfers'),
    history: t('버전 및 충돌', 'History & conflicts'),
    identity: t('이 기기 지문', 'Device fingerprint'),
    settings: t('설정', 'Settings'),
    device: t('기기 공유', 'Share with device'),
    network: t('네트워크', 'Network'),
  }[page]
  const onHome = page === 'home'
  const requests = data.settings.inbox ?? []
  const gear = (
    <IconButton
      title={t('설정', 'Settings')}
      onClick={() => go('settings')}
      marked={!!updateVersion}
    >
      <Settings />
    </IconButton>
  )
  const options: [Tab, string, boolean][] = [
    ['folders', t('폴더', 'Folders'), !!stats.review || !!stats.conflicts || data.settings.paused],
    ['devices', t('기기', 'Devices'), !!data.error],
  ]
  const launch = (
    <label className="row launch">
      <input
        type="checkbox"
        disabled={autostart === undefined}
        checked={autostart ?? false}
        onChange={(e) => startAtLogin(e.target.checked)}
      />
      {t('로그인 시 실행', 'Launch at Login')}
    </label>
  )
  const details = (
    <section className="panel preferences">
      <div className="row appTitle">
        <img width="50" src="/mark.svg" alt="" />
        <div>
          <h2>TailSync</h2>
          <small>v{version}</small>
        </div>
      </div>
      <label className="line between">
        {t('언어', 'Language')}
        <select value={ko ? 'ko' : 'en'} onChange={(e) => lang(e.target.value === 'ko')}>
          <option value="ko">한국어</option>
          <option value="en">English</option>
        </select>
      </label>
      <label className="line between">
        {t('화면 모드', 'Appearance')}
        <select value={theme} onChange={(e) => appearance(e.target.value)}>
          {themeOptions.map((k) => (
            <option key={k} value={k}>
              {k === 'dark'
                ? t('다크', 'Dark')
                : k === 'light'
                  ? t('라이트', 'Light')
                  : t('시스템 설정', 'System')}
            </option>
          ))}
        </select>
      </label>
      <div className="line between">
        <label htmlFor="port">{t('Tailscale 수신 포트', 'Listening port')}</label>
        <div className="row">
          <input
            id="port"
            type="number"
            min={1}
            max={65535}
            value={port ?? ''}
            onChange={(e) => changePort(+e.target.value)}
          />
          <button
            disabled={
              !port ||
              port === data.settings.port ||
              !Number.isInteger(port) ||
              port > 65535 ||
              port < 1
            }
            onClick={() => command('port', { port }, t('포트를 저장했습니다.', 'Port saved.'))}
          >
            {t('저장', 'Save')}
          </button>
        </div>
      </div>
      <div className="line between">
        <button
          className="link"
          onClick={() => {
            select('')
            go('network')
          }}
        >
          {t('네트워크 진단', 'Network diagnostics')}
        </button>
        <button onClick={() => go('identity')}>{t('이 기기 지문', 'Fingerprint')}</button>
      </div>
      {channel && (
        <label className="line between">
          {t('자동으로 업데이트 확인', 'Check for updates automatically')}
          <input
            type="checkbox"
            checked={autoUpdate}
            onChange={(e) => setAutoUpdate(e.target.checked)}
          />
        </label>
      )}
      <div className="line between">
        <span>{t('서명된 업데이트', 'Signed updates')}</span>
        {!channel ? (
          <small>{t('배포 채널 미설정', 'No release channel')}</small>
        ) : (
          <button
            onClick={() =>
              run(async () => {
                const v = await invoke<string | null>('update', { install: false })
                if (!v) say(t('최신 버전입니다.', 'Up to date.'))
                else if (await confirmAction(t, v + t(' 버전을 설치할까요?', ' · Install update?')))
                  await invoke('update', { install: true })
              })
            }
          >
            {t('업데이트 확인', 'Check for updates')}
          </button>
        )}
      </div>
      <button className="line menuRow between" onClick={() => go('requests')}>
        {t('받은 공유 요청', 'Incoming requests')} ({requests.length})
      </button>
      <p>
        {t(
          '창을 닫아도 동기화는 계속됩니다. 종료하려면 트레이 메뉴를 사용하세요.',
          'Sync continues after closing the window. Quit from the tray menu.',
        )}
      </p>
    </section>
  )

  let body: ReactNode
  switch (page) {
    case 'requests':
      body = (
        <Requests
          data={data}
          t={t}
          done={(msg) => {
            say(msg)
            if (requests.length <= 1) home('folders')
            setTimeout(refresh, 200)
          }}
        />
      )
      break
    case 'home':
      body = (
        <Hub
          {...{ data, t, tab, edit, go, copied }}
          rate={rates.at(-1) ?? { up: 0, down: 0 }}
          history={history}
          refresh={reload}
          choose={(id) => {
            select(id)
            go('device')
          }}
          copy={doCopy}
          open={(name) => command('open', { name })}
          pause={() => command('pause', { paused: !data.settings.paused })}
          approve={(name, token) =>
            run(
              async () => {
                await engine('approve', { name, token })
                await refresh()
              },
              t('변경을 승인했습니다.', 'Changes approved.'),
            )
          }
        />
      )
      break
    case 'settings':
      body = details
      break
    case 'network':
      body = <Network {...{ data, t }} focus={device} initialPort={networkPort} refresh={reload} />
      break
    case 'identity':
      body = <Identity {...{ data, t }} copy={doCopy} />
      break
    case 'device':
      body = chosen ? (
        <DeviceDetails
          data={data}
          t={t}
          device={chosen}
          edit={edit}
          inspect={(p) => {
            setNetworkPort(p)
            go('network')
          }}
        />
      ) : (
        <p className="alert">{t('기기를 찾을 수 없습니다.', 'Device unavailable.')}</p>
      )
      break
    case 'traffic':
      body = <Transfers {...{ data, t, rates }} />
      break
    case 'history':
      body = (
        <>
          <div className="tabs historyTabs">
            {[false, true].map((c) => (
              <button
                key={String(c)}
                aria-pressed={c === conflicts}
                className={c === conflicts ? 'selected' : ''}
                onClick={() => {
                  selectHistory(c ? (data.states.find((s) => s.summary.conflicts)?.name ?? '') : '')
                  filter(c)
                }}
              >
                {c
                  ? t('충돌', 'Conflicts') + ' · ' + stats.conflicts
                  : t('버전 기록', 'Version history')}
              </button>
            ))}
          </div>
          <Timeline
            key={String(conflicts) + historyFolder}
            {...{ data, t, fail, conflicts }}
            initial={historyFolder}
          />
        </>
      )
      break
  }
  return (
    <div className="shell">
      <header data-tauri-drag-region="" className="bar">
        {onHome ? (
          <button
            className={'pill ' + state.tone}
            onClick={showStatus}
            aria-live="polite"
            title={data.error || state.label}
          >
            <span className="dot" />
            {state.label}
          </button>
        ) : (
          <button className="back" onClick={back}>
            <ChevronLeft />
            {t('뒤로', 'Back')}
          </button>
        )}
        {onHome ? (
          <div className="tabs segment" role="group" aria-label={t('보기 전환', 'Switch view')}>
            {options.map(([key, label, warn]) => (
              <button
                key={key}
                aria-pressed={tab === key}
                className={tab === key ? 'selected' : ''}
                onClick={() => home(key)}
              >
                <span className={'dot ' + (warn ? 'orange' : tab === key ? 'green' : '')} />
                {label}
              </button>
            ))}
          </div>
        ) : (
          <h1 data-tauri-drag-region="">{title}</h1>
        )}
        <div className="windowActions">
          {onHome && !mac && gear}
          {close}
        </div>
      </header>
      {(offline || error) && (
        <div role="alert" className="alert engineError row">
          <CircleAlert />
          <span className="grow">
            {offline ? t('엔진이 중지됐습니다.', 'Engine offline.') : error}
          </span>
          {offline ? (
            <button onClick={() => run(() => refresh(true))}>{t('시작', 'Start')}</button>
          ) : (
            <IconButton onClick={() => fail('')} title={t('닫기', 'Close')}>
              <X />
            </IconButton>
          )}
        </div>
      )}
      {onHome && <InvitationBanner requests={requests} t={t} onClick={() => go('requests')} />}
      <main ref={section} className={onHome ? 'home' : 'detail'}>
        {body}
      </main>
      <footer>
        <button className="version" onClick={() => go('settings')} title="TailSync">
          {updateVersion ? '↑ ' + updateVersion : 'v' + version}
        </button>
        <div className="row shortcuts">
          {mac && gear}
          <IconButton
            onClick={() => go('traffic')}
            title={t('전송 현황', 'Transfers')}
            marked={!!stats.active}
          >
            <Activity />
          </IconButton>
          <IconButton onClick={() => history()} title={t('버전 기록', 'History')}>
            <History />
          </IconButton>
          <IconButton
            onClick={() => history(data.states.find((s) => s.summary.conflicts)?.name, true)}
            title={t('충돌', 'Conflicts') + ' · ' + stats.conflicts}
            marked={!!stats.conflicts}
          >
            <TriangleAlert />
          </IconButton>
        </div>
        {launch}
      </footer>
      {!mac && (
        <span
          className="resize"
          aria-hidden="true"
          onMouseDown={(e) => {
            if (e.button === 0) void getCurrentWindow().startResizeDragging('SouthEast')
          }}
        />
      )}
      {editor && (
        <FolderEditor
          {...editor}
          data={data}
          t={t}
          close={() => edit(undefined)}
          refresh={() => {
            home('folders')
            setTimeout(refresh, 300)
          }}
          history={history}
          verifyFiles={(name) => {
            edit(undefined)
            run(
              () => engine('scan', { name, verify: true }),
              t('검사를 요청했습니다.', 'Verification requested.'),
            )
          }}
        />
      )}
      {notice && !(onHome && tab === 'devices' && copied) && (
        <div role="status" className="toast">
          <Check />
          {notice}
        </div>
      )}
    </div>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
