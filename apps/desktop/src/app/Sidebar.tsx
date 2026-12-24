import {
  Activity,
  Bell,
  CircleCheck,
  Clock,
  FolderClock,
  History,
  Inbox,
  Laptop,
  Monitor,
  Pause,
  Plus,
  QrCode,
  RefreshCw,
  Settings,
  ShieldAlert,
  Users,
  Wifi,
} from 'lucide-react'
import { RemoveFolderButton } from '../folders/RemoveFolder'
import { FolderIcon } from '../ui/kit'
import {
  onlineDeviceIds,
  sortedDevices,
  folderLabel,
  folderProgress,
  type Status,
  type Folder,
} from '../model'
import { DeviceIcon } from '../home/DeviceIcon'
import { useDesktop } from './workspace'
import { isFolderView, type View } from './useNavigation'
import type { ReactNode } from 'react'

function FolderLink({
  item,
  traffic,
  close,
  online,
  status,
}: {
  item: Folder
  traffic: boolean
  close: () => void
  online: ReadonlySet<string>
  status?: Status
}) {
  const { data, folder, go, route, t } = useDesktop()
  const label = status
    ? folderLabel(t, item, status, data, online)
    : t('상태를 기다리는 중', 'Waiting for status')
  const busy = status?.active || status?.scanning
  const value = status && busy ? folderProgress(status) : undefined
  const paused = item.policy.paused || data.settings.paused
  const active = folder?.name === item.name && route.view !== 'add' && !traffic
  const Icon = paused
    ? Pause
    : busy
      ? RefreshCw
      : status?.summary.review || status?.error
        ? ShieldAlert
        : status?.summary.pending
          ? Clock
          : CircleCheck
  return (
    <button
      className="navItem folderLink"
      title={item.root}
      aria-current={active ? 'page' : undefined}
      onClick={() => {
        close()
        go(traffic ? 'traffic' : 'details', { name: item.name })
      }}
    >
      <FolderIcon size={26} />
      <span className="grow cut">
        {item.name}
        <small className={'cut ' + (busy ? 'progressColor' : '')}>
          {label}
          {value === undefined ? '' : ' · ' + Math.round(value) + '%'}
        </small>
      </span>
      <Icon
        size={15}
        className={
          status?.error ? 'bad' : status?.summary.review ? 'warn' : busy ? 'progressColor' : ''
        }
      />
    </button>
  )
}
export function Sidebar({ visible, close }: { visible: boolean; close: () => void }) {
  const { data, route, go: navigate, t, local, folder } = useDesktop()
  const go: typeof navigate = (...args) => {
    close()
    navigate(...args)
  }
  const online = onlineDeviceIds(data)
  const states = new Map(data.states.map((s) => [s.name, s]))
  const { view } = route
  const traffic = view === 'traffic'
  const devices = view === 'share' || view === 'device'
  let title = t('공유 폴더', 'Shared folders')
  const links: [View, string, ReactNode][] = []
  if (['settings', 'theme', 'network', 'alerts', 'about'].includes(view)) {
    title = t('환경설정', 'Preferences')
    links.push(
      ['settings', t('일반', 'General'), <Settings key="settings" />],
      ['network', t('네트워크', 'Network'), <Wifi key="wifi" />],
      ['alerts', t('알림', 'Notifications'), <Bell key="alerts" />],
      ['about', t('정보', 'About'), <Monitor key="about" />],
    )
  } else if (!isFolderView(route) && ['history', 'conflicts', 'review'].includes(view)) {
    title = t('데이터 보호', 'Data protection')
    links.push(
      ['history', t('버전 기록', 'Version history'), <History key="history" />],
      ['conflicts', t('충돌', 'Conflicts'), <FolderClock key="conflicts" />],
      ['review', t('삭제 검토', 'Deletion review'), <ShieldAlert key="review" />],
    )
  } else if (['requests', 'devices', 'identity'].includes(view)) {
    title = t('기기 공유', 'Sharing')
    links.push(
      ['requests', t('받은 요청', 'Incoming'), <Inbox key="inbox" />],
      ['devices', t('기기 목록', 'Devices'), <Users key="devices" />],
      ['identity', t('내 지문', 'My fingerprint'), <QrCode key="qr" />],
    )
  } else if (devices) title = t('내 기기', 'Devices')
  else if (traffic) title = t('동기화', 'Sync')
  const active = view === 'theme' ? 'settings' : view
  const showFolders = !links.length && !devices
  const inbox = data.settings.inbox?.length ?? 0
  return (
    <nav aria-label={title} className={'sidebar' + (visible ? ' shown' : '')}>
      <div className="navTitle">
        {title}
        <span className="grow" />
        {showFolders && !traffic && folder && view !== 'add' && (
          <RemoveFolderButton item={folder} icon />
        )}
        {showFolders && !traffic && (
          <button className="icon" title={t('새 공유 폴더', 'New share')} onClick={() => go('add')}>
            <Plus />
          </button>
        )}
      </div>
      <div className="navList">
        {traffic && (
          <button className="navItem" aria-current="page" onClick={() => go('traffic')}>
            <Activity />
            {t('전송 현황', 'Transfers')}
          </button>
        )}
        {showFolders &&
          (data.settings.folders.length ? (
            data.settings.folders.map((item) => (
              <FolderLink
                item={item}
                traffic={traffic}
                key={item.name}
                close={close}
                online={online}
                status={states.get(item.name)}
              />
            ))
          ) : (
            <small>{t('등록된 폴더가 없습니다.', 'No shared folders.')}</small>
          ))}
        {inbox > 0 && showFolders && (
          <button className="navItem accent" onClick={() => go('requests')}>
            <Inbox />
            {t('받은 공유 요청', 'View requests')} · {inbox}
          </button>
        )}
        {traffic && (
          <button className="navItem" onClick={() => go('history', { name: folder?.name })}>
            <History />
            {t('버전 기록', 'Version history')}
          </button>
        )}
        {devices &&
          sortedDevices(data).map((device) => (
            <button
              className="navItem"
              key={device.ID}
              aria-current={route.device === device.ID ? 'page' : undefined}
              onClick={() => go(view, { name: folder?.name, device: device.ID })}
            >
              <DeviceIcon os={device.OS} />
              <span className="cut">{device.HostName}</span>
            </button>
          ))}
        {devices && (
          <button className="navItem" onClick={() => go('identity')}>
            <Laptop />
            {local}
          </button>
        )}
        {links.map(([key, label, icon]) => (
          <button
            className="navItem"
            key={key}
            aria-current={key === active ? 'page' : undefined}
            onClick={() =>
              key === view && !route.path ? close() : go(key, { name: folder?.name })
            }
          >
            {icon}
            {label}
          </button>
        ))}
      </div>
      <hr />
      <div className="machineRow">
        <button
          className="machine grow"
          onClick={() => go('devices')}
          title={t('내 기기', 'My devices')}
        >
          <Laptop size={17} />
          <span className="cut">
            {local}
            <small className="localCaption">{t('이 기기', 'This device')}</small>
          </span>
          <i
            className={
              'dot localCaption ' +
              (data.network.BackendState === 'Running' && !data.error ? 'ok' : 'warn')
            }
          />
        </button>
        <button
          className="icon qrShortcut"
          title={t('이 기기 인증서 지문 보기', 'Show my certificate fingerprint')}
          onClick={() => go('identity')}
        >
          <QrCode />
        </button>
      </div>
    </nav>
  )
}
