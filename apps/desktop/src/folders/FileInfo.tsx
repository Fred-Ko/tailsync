import { useState } from 'react'
import {
  CheckCircle2,
  Clock,
  Copy,
  FileCode,
  FolderOpen,
  History,
  Laptop,
  Pause,
  RefreshCw,
  TriangleAlert,
  X,
} from 'lucide-react'
import { copyText } from '../app/useActions'
import { useDesktop } from '../app/workspace'
import { call, type BrowserEntry } from '../api'
import type { Folder, Status, T } from '../model'
import { englishCount } from '../language'
import { confirmAction } from '../confirm'
import { DeviceIcon } from '../home/DeviceIcon'
import { amount, fileType, relativeTime } from '../ui/format'
import { literalPattern } from './patterns'

export function resolveStatus(
  entry: BrowserEntry,
  state: Status,
  path: string,
  t: T,
  paused: boolean,
  peer?: string,
) {
  const file = (state.transfers ?? []).find((f) => f.path === path && (!peer || peer === f.peer))
  const queued = (state.queued ?? []).find((f) => f.path === path && (!peer || peer === f.peer))
  if (entry.excluded) return { label: t('제외됨', 'Excluded'), tone: 'muted', Icon: X }
  if (entry.conflict) return { label: t('충돌', 'Conflict'), tone: 'bad', Icon: TriangleAlert }
  if (paused) return { label: t('일시 정지', 'Paused'), tone: 'muted', Icon: Pause }
  if (state.error || (peer && state.peers[peer]?.error))
    return { label: t('연결 대기', 'Waiting'), tone: 'warn', Icon: Clock }
  if (file)
    return {
      label: file.send ? t('전송 중', 'Sending') : t('수신 중', 'Receiving'),
      tone: 'progressColor',
      Icon: RefreshCw,
    }
  if (queued)
    return {
      label: queued.send ? t('송신 대기', 'Queued') : t('수신 대기', 'Receiving next'),
      tone: 'warn',
      Icon: Clock,
    }
  if (
    entry.directory &&
    state.transfers?.some((f) => f.path.startsWith(path + '/') && (!peer || f.peer === peer))
  )
    return { label: t('동기화 중', 'Syncing'), tone: 'progressColor', Icon: RefreshCw }
  if (!entry.indexed) return { label: t('확인 중', 'Checking'), tone: 'muted', Icon: Clock }
  if (peer ? entry.pending.includes(peer) : entry.pending.length)
    return { label: t('송신 대기', 'Queued'), tone: 'warn', Icon: Clock }
  if (peer && !state.peers[peer]?.connected)
    return { label: t('연결 대기', 'Waiting'), tone: 'muted', Icon: Clock }
  return { label: t('최신 상태', 'Up to date'), tone: 'ok', Icon: CheckCircle2 }
}

type Props = {
  item: Folder
  entry: BrowserEntry
  path: string
  under: string
  state: Status
  close: () => void
  changed: () => void
}
export function FileInfo({ item, entry, path, under, state, close, changed }: Props) {
  const { data, go, local, t, refresh, run, prefs } = useDesktop()
  const [now] = useState(() => Date.now())
  const rule = literalPattern(path)
  const { name, policy } = item
  const direct = policy.ignore.includes(rule)
  const paused = policy.paused || data.settings.paused
  const queue = state.queued?.find((f) => f.path === path)
  const ahead = queue
    ? (state.queued ?? [])
        .filter((f) => f.peer === queue.peer && f.send === queue.send)
        .indexOf(queue) +
      (state.transfers ?? []).filter((f) => f.peer === queue.peer && f.send === queue.send).length
    : 0
  const fullPath =
    item.root.replace(/[\\/]$/, '') +
    (item.root.includes('\\') ? '\\' + path.replaceAll('/', '\\') : '/' + path)
  const toggle = () =>
    run(async () => {
      if (
        !(await confirmAction(
          t,
          path +
            '\n' +
            (direct
              ? t('다시 동기화할까요?', 'Include again?')
              : t(
                  '동기화에서 제외할까요? 기존 파일은 유지됩니다.',
                  'Exclude from sync? Existing files will stay on disk.',
                )),
        ))
      )
        return
      const ignore = direct ? policy.ignore.filter((p) => p !== rule) : [...policy.ignore, rule]
      await call('policy', { name, policy: { ...policy, ignore } })
      await refresh()
      changed()
    })
  return (
    <aside className="inspector">
      <div className="between">
        <h2>{t('파일 정보', 'File info')}</h2>
        <button className="icon" title={t('닫기', 'Close')} onClick={close}>
          <X />
        </button>
      </div>
      <div className="row">
        <FileCode size={32} />
        <div>
          <h3>{entry.name}</h3>
          <small>
            {entry.directory ? t('폴더', 'Folder') : fileType(entry.name)}
            {entry.size !== null && ' · ' + amount(entry.size)}
          </small>
        </div>
      </div>
      <hr />
      <strong>{t('기기별 동기화 상태', 'Per-device status')}</strong>
      <div className="row">
        <Laptop size={18} />
        <div className="grow cut">
          {local}
          <small>
            {t('이 기기', 'This device')}
            {entry.modified ? ' · ' + relativeTime(entry.modified, prefs.ko, now) : ''}
          </small>
        </div>
        <small className={entry.indexed ? 'ok' : 'muted'}>
          {entry.excluded
            ? t('제외됨', 'Excluded')
            : entry.indexed
              ? t('최신 상태', 'Up to date')
              : t('확인 중', 'Checking')}
        </small>
      </div>
      {item.peers.map((p) => {
        const device = Object.values(data.network.Peer ?? {}).find((d) => d.ID === p.id)
        const status = resolveStatus(entry, state, path, t, paused, p.id)
        return (
          <div className="row" key={p.id}>
            <DeviceIcon os={device?.OS} />
            <div className="grow cut">
              {p.name}
              <small>
                {[device?.OS, device?.Online ? t('연결됨', 'Online') : t('오프라인', 'Offline')]
                  .filter(Boolean)
                  .join(' · ')}
              </small>
            </div>
            <small className={status.tone}>{status.label}</small>
          </div>
        )
      })}
      {queue && (
        <div className="queueInfo">
          <strong className="warn row">
            <Clock size={15} />
            {t('전송 순서를 기다리고 있습니다.', 'Queued for transfer.')}
          </strong>
          <small>
            {t(
              `앞선 파일 ${ahead}개가 끝나면 자동으로 전송합니다.`,
              ahead ? `${englishCount(ahead, 'file')} ahead in the queue.` : 'Next in line.',
            )}
          </small>
        </div>
      )}
      <div className="row">
        <button className="primary" onClick={() => go('queue', { name })}>
          {t('전송 현황 보기', 'Transfers')}
        </button>
        <button
          onClick={() =>
            go(entry.conflict ? 'conflicts' : 'history', { name, path, inFolder: true })
          }
        >
          <History />
          {t('변경 기록', 'History')}
        </button>
      </div>
      <div className="grow" />
      <hr />
      <button className="link" onClick={() => run(() => call('show_directory', { name, under }))}>
        <FolderOpen className="fileBlue" />
        {t('폴더에서 보기', 'Show in folder')}
      </button>
      <button
        className="link"
        onClick={() => run(() => copyText(fullPath, t), t('경로를 복사했습니다.', 'Path copied.'))}
      >
        <Copy />
        {t('경로 복사', 'Copy path')}
      </button>
      <button
        className="link"
        onClick={() => (entry.excluded && !direct ? go('selection', { name }) : toggle())}
      >
        <X />
        {direct
          ? t('동기화에 포함', 'Include in sync')
          : entry.excluded
            ? t('제외 규칙 보기', 'View exclusions')
            : t('동기화에서 제외', 'Exclude from sync')}
      </button>
    </aside>
  )
}
