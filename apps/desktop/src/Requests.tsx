import { useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import { Check, ChevronRight, FolderOpen, Inbox, ShieldCheck, Undo2 } from 'lucide-react'
import { confirmAction } from './confirm'
import {
  engine,
  fingerprintLines,
  compatibleModes,
  modeName,
  type Data,
  type ShareRequest,
  type T,
  type Policy,
} from './model'

export function InvitationBanner({
  requests,
  t,
  onClick,
}: {
  requests: ShareRequest[]
  t: T
  onClick: () => void
}) {
  if (!requests.length) return null
  const first = requests[0]
  return (
    <aside className="inviteBanner" aria-live="polite">
      <button onClick={onClick} className="inboxLink">
        <span className="tile">
          <Inbox />
        </span>
        <span className="grow">
          <b className="cut">
            {requests.length === 1
              ? t('폴더 공유 요청', 'Folder request')
              : t('받은 공유 요청', 'Incoming requests') + ' · ' + requests.length}
          </b>
          <small className="cut">
            <bdi>{first.device.name}</bdi>
            {' · '}
            <bdi>{first.share}</bdi>
          </small>
        </span>
        <span className="reviewCTA">
          {t('검토', 'Review')} <ChevronRight />
        </span>
      </button>
    </aside>
  )
}
type Props = { data: Data; t: T; done: (message: string) => void }
export function Requests({ data, t, done }: Props) {
  const requests = data.settings.inbox ?? []
  const [id, pick] = useState('')
  if (!requests.length)
    return (
      <section className="panel empty">
        <Inbox />
        <h3>{t('받은 공유 요청이 없습니다.', 'No incoming requests.')}</h3>
        <p>
          {t(
            '상대 기기가 공유를 요청하면 여기에 표시됩니다.',
            'Folder requests from your devices will appear here.',
          )}
        </p>
      </section>
    )
  const current = requests.find((r) => r.id === id) ?? requests[0]
  const existing = data.settings.folders.find((f) => f.name === current.share)
  return (
    <>
      {requests.length > 1 && (
        <label>
          {t('받은 공유 요청', 'Incoming requests')} ({requests.length})
          <select value={current.id} onChange={(e) => pick(e.target.value)}>
            {requests.map((r) => (
              <option key={r.id} value={r.id}>
                {r.device.name} · {r.share}
              </option>
            ))}
          </select>
        </label>
      )}
      <RequestDetails
        key={current.id + (existing?.anchor ?? '')}
        {...{ data, t, done }}
        request={current}
      />
    </>
  )
}

function RequestDetails({ data, request: r, t, done }: Props & { request: ShareRequest }) {
  const existing = data.settings.folders.find((f) => f.name === r.share)
  const modes = compatibleModes(r.mode)
  const [mode, select] = useState<Policy['mode']>(modes[0])
  const [path, setPath] = useState(''),
    [checked, check] = useState(false),
    [busy, lock] = useState(false),
    [error, fail] = useState('')
  const destination = existing?.root ?? path
  const direction = existing?.policy.mode ?? mode
  const matching = modes.includes(direction)
  const host = r.device.name || r.device.id
  const act = async (op: () => Promise<void>) => {
    if (busy) return
    lock(true)
    fail('')
    try {
      await op()
    } catch (e) {
      fail(String(e))
    } finally {
      lock(false)
    }
  }
  const approve = () =>
    act(async () => {
      if (!destination || !checked || !matching) return
      const summary = [
        host + ' · ' + r.share,
        destination,
        modeName(direction, t),
        direction === 'receive-only'
          ? t(
              '이 폴더의 기존 파일이 변경될 수 있습니다.',
              'Receiving updates may change existing local files.',
            )
          : t(
              '선택한 폴더 안의 기존 파일도 상대에게 전송됩니다.',
              'Existing files in this folder will also be sent to the other device.',
            ),
      ].join('\n')
      if (!(await confirmAction(t, summary))) return
      await engine('accept_share', {
        id: r.id,
        fingerprint: r.fingerprint,
        mode: direction,
        path: existing ? null : path,
        existing: existing?.anchor ?? null,
      })
      done(t('폴더 공유를 승인했습니다.', 'Folder request accepted.'))
    })
  const decline = () =>
    act(async () => {
      if (
        !(await confirmAction(
          t,
          t('이 공유 요청을 거절할까요?', 'Decline this folder request?') +
            '\n' +
            host +
            ' · ' +
            r.share,
        ))
      )
        return
      await engine('decline_share', { id: r.id })
      done(t('요청을 거절했습니다.', 'Request declined.'))
    })
  return (
    <section className="panel requestDetails">
      <div className="row">
        <span className="tile">
          <FolderOpen />
        </span>
        <span className="grow">
          <h2 className="cut" title={r.share}>
            <bdi>{r.share}</bdi>
          </h2>
          <small className="cut" title={host}>
            {t('보낸 기기', 'From')} · <bdi>{host}</bdi> · {modeName(r.mode, t)}
          </small>
        </span>
      </div>
      <div className="requestBody">
        <label>
          {t('이 기기의 저장 위치', 'Local destination')}
          {existing ? (
            <code className="existingPath">{existing.root}</code>
          ) : (
            <button
              className="path"
              disabled={busy}
              onClick={() =>
                act(async () => {
                  const dir = await open({
                    directory: true,
                    multiple: false,
                    title: t('저장할 폴더 선택', 'Choose a local folder'),
                  })
                  if (dir) setPath(dir)
                })
              }
            >
              <FolderOpen />
              {path || t('저장할 폴더 선택', 'Choose a folder')}
            </button>
          )}
        </label>
        {existing && (
          <p className="alert">
            {t(
              '같은 공유 이름이 이미 있습니다. 승인하면 이 폴더에 상대 기기를 추가합니다.',
              'Approval will add this device to your existing folder with this share name.',
            )}
          </p>
        )}
        <label className="between line direction">
          {t('이 기기의 동기화 방향', 'Local direction')}
          {existing || modes.length === 1 ? (
            <strong>{modeName(direction, t)}</strong>
          ) : (
            <select
              disabled={busy}
              value={mode}
              onChange={(e) => select(e.target.value as Policy['mode'])}
            >
              {modes.map((m) => (
                <option value={m} key={m}>
                  {modeName(m, t)}
                </option>
              ))}
            </select>
          )}
        </label>
        {!matching && (
          <p className="alert">
            {t(
              '기존 폴더의 동기화 방향이 요청과 맞지 않습니다. 폴더 설정을 확인하세요.',
              'This request is incompatible with your current folder direction.',
            )}
          </p>
        )}
        <label>
          <span className="row">
            <ShieldCheck />
            {t('보낸 기기의 인증서 지문', 'Sender certificate fingerprint')}
          </span>
          <code>{fingerprintLines(r.fingerprint)}</code>
        </label>
        <label className="row trusted">
          <input
            type="checkbox"
            disabled={busy}
            checked={checked}
            onChange={(e) => check(e.target.checked)}
          />
          {t(
            '보낸 기기에서 QR을 눌러 확인한 64자리 지문과 일치합니다.',
            'I checked all 64 digits against the QR details on the sending device.',
          )}
        </label>
        {(data.settings.paused || existing?.policy.paused) && (
          <small>
            {t(
              '현재 일시 정지 상태입니다. 재개 후 동기화됩니다.',
              'Sync is paused. Resume to transfer files.',
            )}
          </small>
        )}
        {error && (
          <p role="alert" className="alert">
            {error}
          </p>
        )}
      </div>
      <div className="between requestButtons">
        <button className="danger" disabled={busy} onClick={decline}>
          <Undo2 />
          {t('거절', 'Decline')}
        </button>
        <button
          className="primary"
          disabled={busy || !checked || !destination || !matching}
          onClick={approve}
        >
          <Check />
          {busy ? '…' : t('공유 승인', 'Accept share')}
        </button>
      </div>
    </section>
  )
}
