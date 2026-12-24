import { useEffect, useState } from 'react'
import {
  Activity,
  ArrowUp,
  ArrowDown,
  History,
  ArrowLeft,
  ArrowRight,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
} from 'lucide-react'
import { confirmAction } from './confirm'
import {
  bytes,
  engine,
  call,
  sortedDevices,
  versionKind,
  totals,
  type Rate,
  type T,
  type Version,
  type Comparison,
  type Status,
  type Data,
} from './model'
import { DeviceIcon } from './Hub'
function Traffic({ rates, t }: { rates: Rate[]; t: T }) {
  const recent = rates.at(-1) || { up: 0, down: 0 }
  const points = [...Array(Math.max(0, 60 - rates.length)).fill({ up: 0, down: 0 }), ...rates]
  const max = Math.max(1024, ...points.flatMap((p) => [p.up, p.down])) * 1.2
  return (
    <div className="panel traffic">
      <div className="between">
        <h3>{t('실시간 전송량', 'Live throughput')}</h3>
        <small>{t('최근 60초', 'Last 60 seconds')}</small>
      </div>
      <div className="row rates">
        <span className="up">
          <ArrowUp />
          {t('보내기', 'Upload')} <b>{bytes(recent.up)}/s</b>
        </span>
        <span className="down">
          <ArrowDown />
          {t('받기', 'Download')} <b>{bytes(recent.down)}/s</b>
        </span>
      </div>
      <svg
        viewBox="0 0 620 105"
        className="graph"
        preserveAspectRatio="none"
        aria-label={t('전송 속도', 'Transfer speed')}
      >
        {[1, 34, 67, 100].map((y) => (
          <path key={y} stroke="var(--line)" strokeDasharray="3 4" d={'M0 ' + y + ' H620'} />
        ))}
        {(['up', 'down'] as const).map((k) => {
          const d = points
            .map((p, i) => (i ? 'L' : 'M') + (i * 620) / 59 + ' ' + (100 - (p[k] * 98) / max))
            .join(' ')
          return (
            <g key={k} className={k}>
              <defs>
                <linearGradient id={k} x1="0" y1="0" x2="0" y2="1">
                  <stop stopColor="currentColor" stopOpacity=".19" />
                  <stop offset="1" stopColor="currentColor" stopOpacity=".01" />
                </linearGradient>
              </defs>
              <path fill={'url(#' + k + ')'} d={d + ' L620 100 L0 100Z'} />
              <path
                d={d}
                strokeWidth="2.3"
                fill="none"
                stroke="currentColor"
                vectorEffect="non-scaling-stroke"
              />
            </g>
          )
        })}
      </svg>
    </div>
  )
}
export function Timeline({
  initial,
  data,
  t,
  conflicts,
  fail,
}: {
  data: Data
  t: T
  initial?: string
  conflicts: boolean
  fail: (msg: string) => void
}) {
  const [name, select] = useState(initial || data.settings.folders[0]?.name || ''),
    [versions, set] = useState<Version[]>([]),
    [offset, page] = useState(0),
    [generation, reload] = useState(0)
  const [selected, choose] = useState<Version>(),
    [comparison, detail] = useState<Comparison>()
  const compare = async (v: Version) => {
    if (selected?.id === v.id) {
      choose(undefined)
      return
    }
    try {
      const result = await engine<Comparison>('compare', { name, id: v.id })
      detail(result)
      choose(v)
    } catch (e) {
      fail(String(e))
    }
  }
  const paused =
    data.settings.paused || !!data.settings.folders.find((f) => f.name === name)?.policy.paused
  useEffect(() => {
    let active = true
    set([])
    choose(undefined)
    if (paused) return
    if (name)
      engine<Version[]>('history', { name, conflicts, offset })
        .then((v) => {
          if (active) set(v)
        })
        .catch((e) => fail(String(e)))
    return () => {
      active = false
    }
  }, [name, offset, conflicts, generation, paused])
  if (!data.settings.folders.length)
    return (
      <div className="panel empty">
        <History />
        {t('등록된 폴더가 없습니다.', 'No folders registered.')}
      </div>
    )
  const restore = async (v: Version, keep: boolean) => {
    if (
      !(await confirmAction(
        t,
        keep
          ? t('현재 파일을 유지하고 충돌을 해결할까요?', 'Keep the current file and resolve?')
          : t(
              '보관본으로 복구할까요? 현재 파일은 버전에 보관됩니다.',
              'Restore this version? The current file will be archived.',
            ),
      ))
    )
      return
    try {
      await engine('restore', { name, id: v.id, keep })
      reload(generation + 1)
    } catch (e) {
      fail(String(e))
    }
  }
  return (
    <section className="panel timeline">
      <div className="between">
        <select
          aria-label={t('공유', 'Share')}
          value={name}
          onChange={(e) => {
            select(e.target.value)
            page(0)
          }}
        >
          {data.settings.folders.map((f) => (
            <option key={f.name}>{f.name}</option>
          ))}
        </select>
        <button
          className="icon"
          aria-label={t('새로고침', 'Refresh')}
          onClick={() => reload(generation + 1)}
        >
          <RefreshCw />
        </button>
      </div>
      {paused ? (
        <div className="empty">
          {t('기록을 보려면 폴더 동기화를 재개하세요.', 'Resume this folder to view history.')}
        </div>
      ) : (
        !versions.length && (
          <div className="empty">
            <History />
            {conflicts
              ? t('해결할 충돌이 없습니다.', 'No open conflicts.')
              : t('보관된 버전이 없습니다.', 'No archived versions.')}
          </div>
        )
      )}
      {versions.map((v) => (
        <div key={v.id} className="line">
          <div className="grow">
            <b>{v.path}</b>
            <small>
              {new Date(v.time * 1000).toLocaleString(t('ko-KR', 'en-US'))} · {bytes(v.size)} ·{' '}
              {versionKind(v.kind, t)}
            </small>
          </div>
          <button onClick={() => compare(v)}>{t('비교', 'Compare')}</button>
          <button onClick={() => restore(v, false)}>
            <RotateCcw />
            {t('복구', 'Restore')}
          </button>
          {conflicts && (
            <button onClick={() => restore(v, true)}>{t('현재본 유지', 'Keep current')}</button>
          )}
          {selected?.id === v.id && comparison && (
            <div className="full columns diff">
              <div>
                <b>
                  {t('현재 파일', 'Current')} ·{' '}
                  {comparison.current_size != null ? bytes(comparison.current_size) : '—'}
                </b>
                <code>{comparison.current_hash ?? '—'}</code>
                <pre>{comparison.current_text ?? t('미리보기 없음', 'Preview unavailable')}</pre>
              </div>
              <div>
                <b>
                  {t('보관된 버전', 'Archived')} · {bytes(v.size)}
                </b>
                <code>{v.hash}</code>
                <pre>{comparison.archived_text ?? t('미리보기 없음', 'Preview unavailable')}</pre>
              </div>
            </div>
          )}
        </div>
      ))}
      {(offset > 0 || versions.length === 100) && (
        <div className="row">
          <button disabled={!offset} onClick={() => page(offset - 100)}>
            <ArrowLeft />
          </button>
          <button disabled={versions.length < 100} onClick={() => page(offset + 100)}>
            <ArrowRight />
          </button>
        </div>
      )}
    </section>
  )
}

export function Transfers({ data, rates, t }: { data: Data; rates: Rate[]; t: T }) {
  const states = data.states
  const stats = totals(data)
  return (
    <>
      {data.settings.paused ? (
        <p className="alert">
          {t('전체 동기화가 일시 정지되었습니다.', 'All folders are paused.')}
        </p>
      ) : (
        <div className="panel overview">
          <div>
            <small>{t('파일', 'Files')}</small>
            <b>{stats.files.toLocaleString()}</b>
          </div>
          <div>
            <small>{t('크기', 'Size')}</small>
            <b>{bytes(stats.bytes)}</b>
          </div>
          <div>
            <small>{t('대기', 'Queued')}</small>
            <b>{stats.pending}</b>
          </div>
          <div>
            <small>{t('충돌', 'Conflicts')}</small>
            <b>{stats.conflicts}</b>
          </div>
        </div>
      )}
      <Traffic rates={rates} t={t} />
      <section className="panel">
        <h3>{t('전송 현황', 'Transfer activity')}</h3>
        {!states.length && <p>{t('동기화 폴더가 없습니다.', 'No folders registered.')}</p>}
        {states.map((s: Status, i) =>
          data.settings.paused || data.settings.folders[i].policy.paused ? (
            <div className="line between" key={s.name}>
              <b>{s.name}</b>
              <small>{t('일시 정지', 'Paused')}</small>
            </div>
          ) : (
            <div key={s.name} className="line">
              <div className="grow">
                <b>{s.name}</b>
                <small>
                  {s.active} {t('진행 중', 'active')} · {s.summary.pending} {t('대기', 'queued')}
                </small>
              </div>
              <span className="up">↑ {bytes(s.sent)}</span>
              <span className="down">↓ {bytes(s.received)}</span>
              <span>
                {t('재사용', 'Reused')}{' '}
                {bytes(Object.values(s.peers).reduce((n, v) => n + v.stats.reused, 0))}
              </span>
              {(s.transfers ?? []).map((f, i) => (
                <div key={i} className="full">
                  <div className="between">
                    <span className="cut">
                      {f.send ? '↑' : '↓'} {f.path}
                    </span>
                    <small>
                      {bytes(f.done)} / {bytes(f.total)} · {Math.floor((f.done / f.total) * 100)}%
                    </small>
                  </div>
                  <progress aria-label={f.path} value={f.done} max={f.total} />
                </div>
              ))}
            </div>
          ),
        )}
      </section>
      <section className="panel">
        <h3>{t('폴더별 최근 변경', 'Recent changes by folder')}</h3>
        {!states.some((s) => s.recent?.length) && (
          <p>{t('최근 변경이 없습니다.', 'No recent changes.')}</p>
        )}
        {states.map((s) =>
          (s.recent ?? []).map((c) => (
            <div key={s.name + '/' + c.path} className="line">
              <span className="grow">
                {s.name} / {c.path}
              </span>
              <small>{c.local ? t('로컬', 'Local') : t('수신', 'Received')}</small>
              {c.deleted ? t('삭제', 'Deleted') : bytes(c.size)}
            </div>
          )),
        )}
      </section>
    </>
  )
}
export function Network({
  data,
  t,
  focus,
  initialPort,
  refresh,
}: {
  data: Data
  initialPort?: number
  t: T
  focus?: string
  refresh: () => void
}) {
  const [result, report] = useState<{ id: string; message: string; error?: boolean }>()
  const [checking, busy] = useState('')
  const [port, change] = useState(
    initialPort ??
      data.settings.folders.flatMap((f) => f.peers).find((p) => p.id === focus)?.port ??
      7445,
  )
  const peers = sortedDevices(data).sort((a, b) => Number(b.ID === focus) - Number(a.ID === focus))
  const test = async (id: string, op: 'ping' | 'probe') => {
    report(undefined)
    busy(id)
    try {
      report({ id, message: await call<string>(op, { id, port }) })
    } catch (e) {
      report({ id, message: String(e), error: true })
    } finally {
      busy('')
    }
  }
  return (
    <>
      <section className="panel">
        <div className="row">
          <span className="tile">
            <DeviceIcon os={data.network.Self?.OS} />
          </span>
          <div className="grow">
            <b className="cut">{data.network.Self?.HostName || 'TailSync'}</b>
            <small>
              {data.network.Self?.TailscaleIPs?.[0] || 'Tailscale'} · TCP {data.settings.port}
            </small>
          </div>
          <button className="icon" aria-label={t('새로고침', 'Refresh')} onClick={refresh}>
            <RefreshCw />
          </button>
        </div>
        {data.error && <p className="alert">{data.error}</p>}
        <label className="line between">
          {t('지문 조회용 상대 포트', 'Remote fingerprint port')}
          <input
            type="number"
            min={1}
            max={65535}
            value={port}
            onChange={(e) => change(+e.target.value)}
          />
        </label>
      </section>
      <div className="caption">
        <h2>{t('연결 경로 진단', 'Route diagnostics')}</h2>
      </div>
      <section className="cardList panel">
        {!peers.length && (
          <div className="empty">
            <Activity />
            <p>
              {t(
                'Tailscale 로그인 상태와 기기 접근 권한을 확인하세요.',
                'Check Tailscale sign-in and device access permissions.',
              )}
            </p>
          </div>
        )}
        {peers.map((d) => (
          <div className="entry" key={d.ID}>
            <div className="listRow">
              <span className="tile">
                <DeviceIcon os={d.OS} />
              </span>
              <div className="grow">
                <b className="cut">{d.HostName}</b>
                <small className="cut">
                  {!d.Online
                    ? t('오프라인', 'Offline')
                    : d.CurAddr
                      ? 'Direct'
                      : d.Relay
                        ? 'DERP · ' + d.Relay
                        : 'Tailscale'}{' '}
                  · {d.TailscaleIPs?.[0]}
                </small>
              </div>
              <button disabled={!!checking} onClick={() => test(d.ID, 'ping')}>
                {checking === d.ID ? '…' : 'Ping'}
              </button>
              <button
                disabled={!!checking || port < 1 || port > 65535}
                onClick={() => test(d.ID, 'probe')}
              >
                <ShieldCheck />
                {t('지문', 'ID')}
              </button>
            </div>
            {result?.id === d.ID && (
              <code className={result.error ? 'danger' : ''}>{result.message}</code>
            )}
          </div>
        ))}
      </section>
    </>
  )
}
