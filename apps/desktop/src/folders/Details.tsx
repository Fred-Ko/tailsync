import { OpenDirectory } from './OpenDirectory'
import { RemoveFolderButton } from './RemoveFolder'
import { useState } from 'react'
import { HistoryView } from '../history/HistoryView'
import { FolderSettings } from './Limits'
import { Clock, Copy, FolderOpen, Pause, Play, FileText } from 'lucide-react'
import { copyText } from '../app/useActions'
import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { englishCount } from '../language'
import { modeName, folderLabel, folderProgress, type Folder, type Status } from '../model'
import { amount, percent, compactPath } from '../ui/format'
import { Banner, End, FolderIcon, Meter, Row } from '../ui/kit'
import { StatusBar } from '../ui/StatusBar'
import { Explorer } from './Explorer'

export function Details({ item, state }: { item: Folder; state: Status }) {
  const { t, go, route, local, data, pause, pausing } = useDesktop()
  const { name, peers, policy } = item
  const [directory, setDirectory] = useState('')
  const value = folderProgress(state)
  const label = folderLabel(t, item, state, data)
  const paused = data.settings.paused || policy.paused
  const options = [
    ['details', t('개요', 'Overview')],
    ['files', t('파일 탐색기', 'Files')],
    ['queue', t('전송 현황', 'Transfers')],
    ['history', t('변경 기록', 'History')],
    ['conflicts', t('충돌', 'Conflicts') + ' ' + state.summary.conflicts],
    ['folderSettings', t('설정', 'Settings')],
  ] as const
  const devices = [local, ...peers.map((p) => p.name)].join(' ↔ ')
  return (
    <>
      <main className="detail">
        <header className="folderHead">
          <div className="folderTitle">
            <FolderIcon size={48} />
            <div className="grow">
              <h1 className="cut">{name}</h1>
              <small className="cut">{devices + ' · ' + modeName(policy.mode, t)}</small>
            </div>
            <div className="headProgress">
              <div className="between">
                <strong>{label}</strong>
                <b className="mono">{value === undefined ? '…' : Math.round(value) + '%'}</b>
              </div>
              <progress value={value} max="100" aria-label={label} />
            </div>
            <OpenDirectory name={name} under={route.view === 'files' ? directory : ''} />
            <button disabled={pausing} onClick={() => pause(item)}>
              {paused ? <Play /> : <Pause />}
              {paused ? t('재개', 'Resume') : t('일시 정지', 'Pause')}
            </button>
          </div>
          <nav className="detailTabs">
            {options.map(([key, tab]) => (
              <button
                key={key}
                aria-current={key === route.view ? 'page' : undefined}
                onClick={() => go(key, { name, inFolder: true })}
              >
                {tab}
              </button>
            ))}
          </nav>
        </header>
        {route.view === 'files' ? (
          <Explorer item={item} state={state} under={directory} change={setDirectory} />
        ) : route.view === 'history' || route.view === 'conflicts' ? (
          <HistoryView key={JSON.stringify([route.view, route.path])} />
        ) : route.view === 'folderSettings' ? (
          <FolderSettings item={item} />
        ) : route.view === 'queue' ? (
          <Queue item={item} state={state} />
        ) : (
          <Overview item={item} state={state} label={label} value={value} devices={devices} />
        )}
      </main>
      <StatusBar title={name} detailed />
    </>
  )
}

function Overview({
  item,
  state,
  label,
  value,
  devices,
}: {
  item: Folder
  state: Status
  label: string
  value?: number
  devices: string
}) {
  const { t, go, run } = useDesktop()
  const { name, policy } = item
  const { summary } = state
  const count = state.completed || state.last_transfer?.completed || 0
  const waiting = state.queued?.[0]
  return (
    <section className="overview scroll">
      <div className="row">
        <FolderIcon size={42} />
        <h2 className="cut">{name}</h2>
        <End>
          <button className="primary" onClick={() => go('files', { name })}>
            <FolderOpen />
            {t('파일 탐색기', 'File explorer')}
          </button>
        </End>
      </div>
      <hr />
      <Row label={t('로컬 경로', 'Local path')}>
        <button
          className="link cut"
          title={item.root}
          onClick={() => run(() => call('open', { name }))}
        >
          {compactPath(item.root)}
        </button>
        <button
          className="icon"
          title={t('경로 복사', 'Copy path')}
          onClick={() =>
            run(() => copyText(item.root, t), t('경로를 복사했습니다.', 'Path copied.'))
          }
        >
          <Copy />
        </button>
      </Row>
      <Row label={t('공유 기기', 'Devices')}>
        <button
          className="link cut"
          aria-label={t('기기 공유', 'Share folder')}
          onClick={() => go('share', { name })}
        >
          {devices} · {t('기기 공유', 'Share')}
        </button>
      </Row>
      <Row label={t('동기화 방향', 'Direction')}>{modeName(policy.mode, t)}</Row>
      <hr />
      <div className="between">
        <strong>{t('동기화 현황', 'Sync status')}</strong>
        <button className="link" onClick={() => go('traffic', { name })}>
          {label}
        </button>
      </div>
      <progress value={value} max="100" aria-label={t('동기화 현황', 'Sync status')} />
      <div className="between">
        <small>
          {state.scanning
            ? summary.scanned + t('개 검사', ' scanned')
            : count
              ? count.toLocaleString() + t('개 처리', ' processed')
              : t(`${summary.files.toLocaleString()}개 파일`, englishCount(summary.files, 'file'))}
        </small>
        <small>{t('남은 파일 ', 'Remaining ') + summary.pending.toLocaleString()}</small>
      </div>
      {summary.review && (
        <button className="destructive" onClick={() => go('review', { name })}>
          {t('변경 검토', 'Review changes')} · {summary.review.count}
        </button>
      )}
      {state.error && <Banner tone="bad">{state.error}</Banner>}
      {waiting && (
        <div className="row warn">
          <Clock size={15} />
          {waiting.path + t(' 파일이 대기 중입니다.', ' is queued.')}
        </div>
      )}
      <div className="row folderActions">
        <button onClick={() => go('selection', { name })}>
          {t('선택 동기화', 'Selective sync')}
        </button>
        <button onClick={() => go('folderSettings', { name, inFolder: true })}>
          {t('폴더 설정', 'Folder settings')}
        </button>
        <RemoveFolderButton item={item} />
      </div>
    </section>
  )
}

function Queue({ item, state }: { item: Folder; state: Status }) {
  const { t, local, go } = useDesktop()
  const current = state.transfers ?? []
  const queued = state.queued ?? []
  const live = new Set([...current, ...queued].map((f) => f.path))
  const recent = (state.recent ?? []).filter((f) => !f.deleted && !live.has(f.path)).slice(0, 3)
  const peer =
    item.peers.find((p) => p.id === (current[0]?.peer ?? state.last_transfer?.peer))?.name ??
    item.peers[0]?.name
  return (
    <section className="overview scroll">
      <h2>{t('전송 대기열', 'Transfer queue')}</h2>
      <small>{[local, peer].filter(Boolean).join(current[0]?.send ? ' → ' : ' ↔ ')}</small>
      {current.map((file, i) => (
        <Meter
          key={file.path + i}
          label={file.path}
          value={percent(file.done, file.total)}
          caption={
            amount(file.done) +
            ' / ' +
            amount(file.total) +
            (file.send ? t(' · 전송 중', ' · Sending') : t(' · 수신 중', ' · Receiving'))
          }
        />
      ))}
      {queued.map((file, i) => (
        <div key={file.path + i} className="row">
          <Clock />
          {file.path}
          <End>
            <small>
              {amount(file.total)} · {t('대기', 'Queued')}
            </small>
          </End>
        </div>
      ))}
      {recent.length > 0 && (
        <>
          <hr />
          <small>{t('최근 변경', 'Recent changes')}</small>
          {recent.map((f) => (
            <div className="row" key={f.path}>
              <FileText />
              <span className="cut">{f.path}</span>
              <End>
                <small>{amount(f.size)}</small>
              </End>
            </div>
          ))}
        </>
      )}
      {!live.size && <small>{t('전송 중인 파일이 없습니다.', 'No active transfers.')}</small>}
      <button onClick={() => go('traffic', { name: item.name })}>
        {t('전송 현황 보기', 'View activity')}
      </button>
    </section>
  )
}
