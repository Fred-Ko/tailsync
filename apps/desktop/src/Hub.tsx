import { memo, useState } from 'react'
import { QRCodeSVG } from 'qrcode.react'
import {
  Activity,
  ArrowDown,
  ArrowUp,
  Check,
  ChevronRight,
  Copy,
  FolderOpen,
  FolderPlus,
  FolderSync,
  Laptop,
  Monitor,
  Pause,
  Play,
  RefreshCw,
  Server,
  Smartphone,
  Tablet,
  WifiOff,
} from 'lucide-react'
import {
  bytes,
  stateText,
  shareState,
  sortedDevices,
  onlineDeviceIds,
  sharesByDevice,
  indexLabel,
  totals,
  fingerprintLines,
  type T,
  type Data,
  type Folder,
  type Device,
  type Rate,
  type Status,
  type View,
  type Editor,
  type Tab,
} from './model'
import { confirmAction } from './confirm'

type HubProps = {
  data: Data
  t: T
  tab: Tab
  go: (view: View) => void
  rate: Rate
  edit: (editor: Editor) => void
  open: (name: string) => void
  copy: () => void
  copied: boolean
  pause: () => void
  approve: (name: string, token: string) => void
  history: (name: string, conflicts: boolean) => void
  refresh: () => void
}

export const Fingerprint = memo(function Fingerprint({
  value,
  large = false,
}: {
  value: string
  large?: boolean
}) {
  return (
    <QRCodeSVG
      value={value}
      minVersion={5}
      marginSize={4}
      level="M"
      size={large ? 180 : 90}
      fgColor="#16181c"
      bgColor="#fff"
      aria-hidden="true"
    />
  )
})

export function Identity({ data, copy, t }: { data: Data; copy: () => void; t: T }) {
  return (
    <section className="panel identity">
      <Fingerprint value={data.identity} large />
      <h2>{data.network.Self?.HostName || 'TailSync'}</h2>
      <p>
        {t(
          '상대 기기에 표시되는 지문과 64자리 전체를 대조하세요. QR에는 이 기기의 공개 인증서 지문만 들어 있습니다.',
          'Compare all 64 digits on the other device. This QR only contains the public certificate fingerprint.',
        )}
      </p>
      <code>{fingerprintLines(data.identity)}</code>
      <button className="primary" onClick={copy}>
        <Copy />
        {t('지문 복사', 'Copy fingerprint')}
      </button>
    </section>
  )
}
export function DeviceIcon({ os }: { os?: string }) {
  const name = os?.toLowerCase() || ''
  if (/android|ios|iphone/.test(name)) return <Smartphone />
  if (/ipad/.test(name)) return <Tablet />
  if (/mac|darwin/.test(name)) return <Laptop />
  if (/nas|server/.test(name)) return <Server />
  return <Monitor />
}

function ReviewBox({ s, t, approve }: { s: Status; t: T; approve: HubProps['approve'] }) {
  const r = s.summary.review
  if (!r) return null
  const title =
    r.reason === 'incoming-delete'
      ? t('상대 기기의 삭제 요청', 'Incoming deletion request')
      : r.reason === 'recovery'
        ? t('복구한 인덱스 확인', 'Verify recovered index')
        : r.reason === 'mass-overwrite'
          ? t('대량 덮어쓰기 감지', 'Mass overwrite detected')
          : t('삭제 보호', 'Deletion guard')
  return (
    <div className="alert review">
      <strong>
        {title} · {r.count}
      </strong>
      {r.sample.length > 0 && (
        <p>
          {r.sample.join(' · ')}
          {r.count > r.sample.length ? ' …' : ''}
        </p>
      )}
      <button
        onClick={async () => {
          const prompt =
            r.reason === 'incoming-delete'
              ? t('이 기기에서 삭제를 허용할까요?', 'Allow deletion on this device?')
              : t(
                  '변경 사항을 모든 연결 기기에 전파할까요?',
                  'Propagate changes to all paired devices?',
                )
          if (await confirmAction(t, [s.name, title + ' · ' + r.count, prompt].join('\n')))
            approve(s.name, r.token)
        }}
      >
        {t('검토 후 승인', 'Approve changes')}
      </button>
    </div>
  )
}

function FolderRow({
  folder,
  status: s,
  hub,
  online,
}: {
  folder: Folder
  status: Status
  hub: HubProps
  online: ReadonlySet<string>
}) {
  const { t, data, edit, open, history, go, approve } = hub
  const [label, tone] = stateText(t, folder, s, data, online)
  const paused = folder.policy.paused || data.settings.paused
  const failures = Object.entries(s.peers).filter(([, peer]) => peer.error)
  const peers = folder.peers.map((p) => p.name).join(', ')
  const controls = () => edit({ folder, page: 'general' })
  const right =
    paused || s.error
      ? { name: t('설정', 'Manage'), action: controls }
      : s.summary.conflicts
        ? { name: t('충돌 보기', 'Resolve'), action: () => history(folder.name, true) }
        : shareState(s)
          ? { name: t('요청 관리', 'Requests'), action: () => edit({ folder, page: 'share' }) }
          : !folder.peers.length
            ? { name: t('공유', 'Share'), action: () => edit({ folder, page: 'share' }) }
            : s.active
              ? { name: t('전송 보기', 'Transfers'), action: () => go('traffic') }
              : { name: t('열기', 'Open'), action: () => open(folder.name) }
  const sub =
    s.active && s.transfers?.length
      ? s.transfers.map((v) => Math.floor((v.done / v.total) * 100) + '%').join(' · ')
      : peers || (paused || s.error ? '' : bytes(s.summary.bytes))
  return (
    <article className="entry">
      <div className="listRow">
        <button
          className="tile"
          onClick={() => open(folder.name)}
          aria-label={t('폴더 열기', 'Open folder') + ' ' + folder.name}
          title={folder.root}
        >
          {s.active ? <FolderSync /> : <FolderOpen />}
        </button>
        <button
          className="nameButton"
          onClick={controls}
          title={t('폴더 설정', 'Folder settings') + ' · ' + folder.root}
        >
          <b className="cut">{folder.name}</b>
          <span className="meta">
            <span className={'dot ' + tone} />
            <span className={'state ' + tone}>{label}</span>
            <span className="cut">{sub ? ' · ' + sub : ''}</span>
          </span>
        </button>
        <button className="rowAction" onClick={right.action}>
          {right.name}
        </button>
      </div>
      <ReviewBox {...{ s, t, approve }} />
      {s.error && (
        <p className="alert" role="alert">
          {s.error}
        </p>
      )}
      {failures.map(([id, p]) => (
        <p className="alert" key={id}>
          {folder.peers.find((peer) => peer.id === id)?.name} · {p.error}
        </p>
      ))}
    </article>
  )
}

export function DeviceRow({
  device: d,
  count,
  t,
  choose,
}: {
  device: Device
  count: number
  t: T
  choose: (id: string) => void
}) {
  const via = d.Online
    ? d.CurAddr
      ? t('직접 연결', 'Direct')
      : d.Relay
        ? 'DERP · ' + d.Relay
        : t('온라인', 'Online')
    : t('오프라인', 'Offline')
  const tone = !d.Online ? 'gray' : !d.CurAddr && d.Relay ? 'orange' : 'green'
  return (
    <article className="entry">
      <div className={'listRow ' + (!d.Online ? 'dimmed' : '')}>
        <button
          className="nameButton deviceButton"
          onClick={() => choose(d.ID)}
          title={d.TailscaleIPs?.join(', ')}
        >
          <span className="tile">
            <DeviceIcon os={d.OS} />
          </span>
          <span className="grow">
            <b className="cut">{d.HostName || d.DNSName || d.ID}</b>
            <span className={'meta ' + tone}>
              {d.Online ? (
                <span className="signal">
                  <i />
                  <i />
                  <i />
                </span>
              ) : (
                <span className="dot gray" />
              )}
              <span className="cut">
                {via} · {count ? count + t('개 공유', ' shared') : d.OS}
              </span>
            </span>
          </span>
        </button>
        <button className="rowAction" onClick={() => choose(d.ID)}>
          {count ? t('관리', 'Manage') : d.Online ? t('공유', 'Share') : t('상세', 'Details')}
        </button>
      </div>
    </article>
  )
}

export function Hub(props: HubProps & { choose: (id: string) => void }) {
  const { data, t, tab, go, edit, refresh, pause, rate, copy } = props
  const folders = tab === 'folders'
  const stats = totals(data)
  const self = data.network.Self
  const online = data.network.BackendState === 'Running' && !data.error
  const peers = folders ? [] : sortedDevices(data)
  const onlineIds = onlineDeviceIds(data)
  const counts = sharesByDevice(folders ? [] : data.settings.folders)
  const paused = data.settings.paused
  const rates = rate.up + rate.down > 0
  const idTitle = t('내 인증서 지문 보기', 'Show my certificate fingerprint')
  return (
    <div className="hub">
      <section className="local">
        <div className="caption">
          <h2>{t('이 기기', 'This Device')}</h2>
          <button
            className="captionAction"
            onClick={() => go('traffic')}
            title={t('실시간 전송량', 'Live throughput')}
          >
            {rates ? (
              <>
                <ArrowUp />
                {bytes(rate.up)}/s <ArrowDown />
                {bytes(rate.down)}/s
              </>
            ) : (
              indexLabel(data, t)
            )}
            <ChevronRight />
          </button>
        </div>
        <div className="panel hostCard">
          <div className="localInfo">
            <button
              className="nameButton hostName"
              onClick={() => go('network')}
              title={t('네트워크 진단', 'Network diagnostics')}
            >
              <span className="tile">{online ? <DeviceIcon os={self?.OS} /> : <WifiOff />}</span>
              <span className="grow">
                <b className="cut">{self?.HostName || 'TailSync'}</b>
                <small className="cut">
                  {online
                    ? folders
                      ? ['Tailscale', self?.TailscaleIPs?.[0]].filter(Boolean).join(' · ')
                      : t('QR로 확인하거나 지문을 복사하세요', 'Scan QR or copy fingerprint')
                    : t('Tailscale 연결 확인', 'Check Tailscale connection')}
                </small>
              </span>
            </button>
            <div className="hostActions">
              <button
                className={'primary' + (!folders && props.copied ? ' copied' : '')}
                onClick={folders ? () => edit({}) : copy}
              >
                {folders ? (
                  <>
                    <FolderPlus />
                    {t('폴더 추가', 'Add folder')}
                  </>
                ) : props.copied ? (
                  <>
                    <Check />
                    {t('복사 완료', 'Copied')}
                  </>
                ) : (
                  <>
                    <Copy />
                    {t('지문 복사', 'Copy fingerprint')}
                  </>
                )}
              </button>
              <button
                className="secondary pause"
                onClick={pause}
                title={paused ? t('모두 재개', 'Resume all') : t('모두 일시 정지', 'Pause all')}
                aria-label={
                  paused ? t('모두 재개', 'Resume all') : t('모두 일시 정지', 'Pause all')
                }
              >
                {paused ? <Play /> : <Pause />}
                <span>{paused ? t('재개', 'Resume') : t('일시 정지', 'Pause')}</span>
              </button>
            </div>
          </div>
          <button
            className="qr"
            aria-label={idTitle}
            title={idTitle}
            onClick={() => go('identity')}
          >
            <Fingerprint value={data.identity} />
          </button>
        </div>
      </section>
      <section className="collection">
        <div className="caption">
          <h2>{folders ? t('내 폴더', 'My Folders') : t('내 기기', 'My Devices')}</h2>
          {folders ? (
            <button className="captionAction" onClick={() => go('traffic')}>
              {stats.pending
                ? stats.pending + t('개 대기', ' queued')
                : t('전송 현황', 'Transfers')}
              <ChevronRight />
            </button>
          ) : (
            <button className="captionAction" onClick={refresh}>
              <RefreshCw />
              {t('새로고침', 'Refresh')}
            </button>
          )}
        </div>
        <div className="panel cardList" key={tab}>
          {folders ? (
            data.settings.folders.length ? (
              data.settings.folders.map((folder, i) => (
                <FolderRow
                  key={folder.anchor ?? folder.name}
                  hub={props}
                  folder={folder}
                  online={onlineIds}
                  status={data.states[i]}
                />
              ))
            ) : data.settings.inbox?.length ? (
              <div className="empty">
                <FolderSync />
                <h3>{t('공유할 폴더가 도착했습니다', 'A folder has been shared with you')}</h3>
                <p>
                  {t(
                    '받은 요청에서 저장 위치를 선택하세요.',
                    'Choose a destination in the incoming request.',
                  )}
                </p>
                <button onClick={() => go('requests')}>
                  {t('받은 요청 보기', 'View requests')}
                </button>
              </div>
            ) : (
              <div className="empty">
                <FolderSync />
                <h3>{t('첫 폴더를 추가하세요', 'Add your first folder')}</h3>
                <p>
                  {t(
                    '공유할 폴더를 선택하거나 받은 요청을 확인하세요.',
                    'Choose a folder or review incoming requests.',
                  )}
                </p>
                <button onClick={() => edit({})}>{t('폴더 선택', 'Choose folder')}</button>
              </div>
            )
          ) : peers.length ? (
            peers.map((d) => (
              <DeviceRow
                key={d.ID}
                device={d}
                t={t}
                count={counts.get(d.ID) ?? 0}
                choose={props.choose}
              />
            ))
          ) : (
            <div className="empty">
              <Laptop />
              <h3>{t('표시할 기기가 없습니다', 'No devices found')}</h3>
              <p>
                {t(
                  '두 기기의 Tailscale 로그인 상태와 접근 권한을 확인하세요.',
                  'Check Tailscale sign-in and permissions on both devices.',
                )}
              </p>
              <button onClick={() => go('network')}>{t('네트워크 확인', 'Check network')}</button>
            </div>
          )}
        </div>
      </section>
    </div>
  )
}

export function DeviceDetails({
  device: d,
  data,
  t,
  edit,
  inspect,
}: {
  device: Device
  data: Data
  t: T
  edit: HubProps['edit']
  inspect: (port: number) => void
}) {
  const [port, change] = useState(
    data.settings.folders.flatMap((f) => f.peers).find((p) => p.id === d.ID)?.port ?? 7445,
  )
  const folders = data.settings.folders
  const valid = Number.isInteger(port) && port > 0 && port <= 65535
  const add = (folder?: Folder) => {
    const paired = folder?.peers.some((p) => p.id === d.ID)
    edit({ folder, device: paired ? undefined : d.ID, page: folder ? 'share' : 'general', port })
  }
  return (
    <>
      <section className="panel">
        <div className="row">
          <span className="tile">
            <DeviceIcon os={d.OS} />
          </span>
          <div className="grow">
            <h2 className="cut">{d.HostName}</h2>
            <small>
              {d.OS} · {d.TailscaleIPs?.[0]} ·{' '}
              {d.Online ? t('온라인', 'Online') : t('오프라인', 'Offline')}
            </small>
          </div>
        </div>
        <div className="line between">
          <label className="row">
            {t('상대 포트', 'Remote port')}
            <input
              type="number"
              min={1}
              max={65535}
              value={port}
              onChange={(e) => change(+e.target.value)}
            />
          </label>
          <button disabled={!valid} onClick={() => inspect(port)}>
            <Activity />
            {t('진단', 'Diagnose')}
          </button>
        </div>
      </section>
      <div className="caption">
        <h2>{t('공유할 폴더 선택', 'Select a folder to share')}</h2>
      </div>
      <div className="panel cardList">
        {folders.map((f) => (
          <div key={f.name} className="entry">
            <button className="listRow menuRow" disabled={!valid} onClick={() => add(f)}>
              <span className="tile">
                <FolderOpen />
              </span>
              <span className="grow cut">{f.name}</span>
              {f.peers.some((p) => p.id === d.ID) ? (
                <Check className="green" />
              ) : (
                <span>{t('공유', 'Share')}</span>
              )}
              <ChevronRight />
            </button>
          </div>
        ))}
        <div className="entry">
          <button className="listRow menuRow" disabled={!valid} onClick={() => add()}>
            <span className="tile">
              <FolderPlus />
            </span>
            {t('새 폴더 추가', 'Add a new folder')}
            <ChevronRight />
          </button>
        </div>
      </div>
    </>
  )
}
