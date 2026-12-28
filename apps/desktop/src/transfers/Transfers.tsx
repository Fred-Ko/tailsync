import { OpenDirectory } from '../folders/OpenDirectory'
import { waitingForPeer } from './continuity'
import { FileText, List } from 'lucide-react'
import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { progressText } from '../model'
import { englishCount } from '../language'
import { amount, percent } from '../ui/format'
import { Banner, End, FileLine, Meter, Page, Row } from '../ui/kit'
import type { TransferFile } from '../contracts'

function FileProgress({ file, paused }: { file: TransferFile; paused: boolean }) {
  const { rates } = useDesktop()
  const speed = rates.at(-1)
  const rate = paused ? 0 : file.send ? speed?.up : speed?.down
  return (
    <Meter
      label={file.path}
      value={percent(file.done, file.total)}
      caption={amount(file.done) + ' / ' + amount(file.total) + ' · ' + amount(rate ?? 0) + '/s'}
    />
  )
}

export function Transfers({ inline = false }: { inline?: boolean }) {
  const { t, go, data, folder, status, local, pause, pausing, run, route } = useDesktop()
  if (!folder || !status)
    return (
      <Page title={t('전송 현황', 'Transfers')}>
        <small>{t('동기화 폴더가 없습니다.', 'No folders registered.')}</small>
      </Page>
    )
  const { name, policy, peers } = folder
  const { summary, transfers = [], queued = [], last_transfer: last } = status
  const paused = data.settings.paused || policy.paused
  const peer = peers.find((d) => d.id === (transfers[0]?.peer ?? last?.peer)) ?? peers[0]
  const offline = waitingForPeer(data, folder, status)
  const scanning = status.scanning && !paused
  const complete =
    !paused &&
    !offline &&
    !status.active &&
    !scanning &&
    !summary.pending &&
    !summary.review &&
    !status.error &&
    !summary.conflicts &&
    !!last
  const count = complete ? last.completed : (status.completed ?? 0)
  const live = status.current_transfers ?? []
  const received = live.some((report) => !report.send)
  const reused = complete
    ? last.reused
    : live.length
      ? live.reduce((n, r) => n + r.reused, 0)
      : last
        ? 0
        : (status.reused ?? 0)
  const payload = complete
    ? last.payload
    : live.length
      ? live.reduce((n, r) => n + r.payload, 0)
      : last
        ? 0
        : status.sent + status.received
  // 수신 시 상대 기기의 전체 대기 수는 아직 알 수 없다.
  const total = complete
    ? count
    : summary.pending && !received && live.length <= 1
      ? count + summary.pending
      : undefined
  const receiving = transfers[0] ? !transfers[0].send : live.length ? received : !last?.send
  const subtitle = paused
    ? t('일시 정지', 'Paused')
    : offline
      ? t('다시 연결하는 중', 'Reconnecting')
      : scanning
        ? t('대량 변경 감지', 'Scanning changes')
        : inline
          ? peer?.name || local
          : name + ' · ' + (peer?.name || local)
  const title = inline
    ? name
    : complete
      ? t('동기화 완료', 'Sync complete')
      : t('전송 현황', 'Transfers')
  const params = { name }
  return (
    <Page
      title={title}
      subtitle={subtitle}
      tools={
        <>
          <OpenDirectory name={name} />
          {!inline && (
            <button
              className="icon"
              title={t('전송 대기열', 'Queue')}
              onClick={() => go('queue', params)}
            >
              <List />
            </button>
          )}
        </>
      }
      actions={
        <>
          {inline && !scanning && (
            <button className="link" onClick={() => go('traffic', params)}>
              {t('전송 현황', 'Transfers')}
            </button>
          )}
          <End>
            {status.summary.review ? (
              <button className="primary" onClick={() => go('review', params)}>
                {t('목록 검토', 'Review list')}
              </button>
            ) : offline && !paused ? (
              <button className="primary" onClick={() => go('network', { name, device: peer?.id })}>
                {t('네트워크 진단', 'Diagnostics')}
              </button>
            ) : complete ? (
              <button className="primary" onClick={() => run(() => call('open', params))}>
                {t('폴더 열기', 'Open folder')}
              </button>
            ) : inline && scanning ? (
              <button className="primary" onClick={() => go('traffic', params)}>
                {t('전송 현황', 'Transfers')}
              </button>
            ) : (
              <button className="primary" disabled={pausing} onClick={() => pause(folder)}>
                {paused ? t('재개', 'Resume') : t('일시 정지', 'Pause')}
              </button>
            )}
          </End>
        </>
      }
    >
      {route.message && <Banner tone="ok">{route.message}</Banner>}
      {paused ? (
        <Banner tone="warn">
          {data.settings.paused
            ? t('전체 동기화가 일시 정지되었습니다.', 'All folders are paused.')
            : t(
                '전송이 멈췄습니다. 진행 위치는 유지됩니다.',
                'Paused. Transfer progress is retained.',
              )}
        </Banner>
      ) : status.error || summary.review ? (
        <Banner tone="bad">
          {status.error || t('변경 검토가 필요합니다.', 'Changes require review.')}
        </Banner>
      ) : offline ? (
        <Banner tone="bad">
          {(peer?.name ?? 'Tailscale') + t('에 연결할 수 없습니다.', ' is unreachable.')}
        </Banner>
      ) : scanning ? (
        <Banner>{t('변경된 파일을 확인하고 있습니다.', 'Checking changed files.')}</Banner>
      ) : complete ? (
        <Banner tone="ok">
          {t(
            `${count.toLocaleString()}개 항목을 반영했습니다.`,
            `${englishCount(count, 'item')} processed.`,
          )}
        </Banner>
      ) : null}
      {scanning ? (
        <>
          <Row label={t('인덱스 파일', 'Indexed files')}>{summary.files.toLocaleString()}</Row>
          <Row label={t('전체 크기', 'Total size')}>{amount(summary.bytes)}</Row>
          <Row label={t('확인한 파일', 'Scanned')} accent>
            {progressText(status, t)}
          </Row>
        </>
      ) : transfers.length ? (
        <div className="stack scroll">
          {transfers.map((file) => (
            <FileProgress
              key={file.path + file.peer + file.send}
              file={file}
              paused={paused || offline}
            />
          ))}
          {queued.map((file, i) => (
            <FileLine
              key={file.path + i}
              icon={<FileText />}
              name={file.path}
              size={amount(file.total)}
              detail={t('대기', 'Queued')}
            />
          ))}
        </div>
      ) : (
        <>
          <Meter
            label={
              paused
                ? t('일시 정지', 'Paused')
                : complete
                  ? t('처리 완료', 'Complete')
                  : reused > 0 && receiving
                    ? t('수신 기기에서 복사 중', 'Reusing content')
                    : status.active
                      ? t('동기화 중', 'Syncing')
                      : t('전송 대기', 'Waiting')
            }
            value={total ? percent(count, total) : undefined}
            caption={
              total
                ? count.toLocaleString() +
                  ' / ' +
                  total.toLocaleString() +
                  t('개 처리', ' processed')
                : progressText(status, t) || t('대기 중', 'Waiting')
            }
          />
          <Row label={t('재사용한 용량', 'Reused')} accent>
            {amount(reused)}
          </Row>
          <Row label={t('파일 본문 전송', 'File payload')}>{amount(payload)}</Row>
          {!complete && !received && (!paused || summary.pending > 0) && (
            <Row label={t('남은 파일', 'Remaining')}>
              {t(`${summary.pending.toLocaleString()}개`, englishCount(summary.pending, 'file'))}
            </Row>
          )}
        </>
      )}
    </Page>
  )
}
