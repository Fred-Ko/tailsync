import { confirmAction } from './confirm'
import { useEffect, useRef, useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import { Check, ChevronRight, FolderOpen, ShieldCheck, Trash2, X } from 'lucide-react'
import {
  call,
  defaults,
  decisionLabel,
  engine,
  type Data,
  type Policy,
  type T,
  type Editor,
  fingerprintLines,
} from './model'
type Props = Editor & {
  data: Data
  t: T
  close: () => void
  refresh: () => void
  history: (name: string, conflicts: boolean) => void
  verifyFiles: (name: string) => void
}
function Tree({
  root,
  under = '',
  ignore,
  change,
  t,
}: {
  root: string
  under?: string
  ignore: string[]
  change: (a: string[]) => void
  t: T
}) {
  const [list, set] = useState<{ children: string[]; files: number }>(),
    [expanded, expand] = useState(''),
    [error, fail] = useState('')
  useEffect(() => {
    let active = true
    call<{ children: string[]; files: number }>('tree', { root, under })
      .then((r) => {
        if (active) set(r)
      })
      .catch((e) => fail(String(e)))
    return () => {
      active = false
    }
  }, [under, root])
  if (error) return <p className="danger">{error}</p>
  if (!list) return <small>…</small>
  return (
    <div className="tree">
      {!under && (
        <small>
          {list.children.length} {t('개 하위 폴더', 'folders')} · {list.files}{' '}
          {t('개 최상위 파일', 'top-level files')}
        </small>
      )}
      {list.children.map((part) => {
        const path = under ? under + '/' + part : part
        const rule = path.replace(/([?*\[\]{}\\])/g, '\\$1')
        return (
          <div key={path}>
            <div className="row">
              <input
                type="checkbox"
                aria-label={path}
                checked={!ignore.includes(rule)}
                onChange={(e) =>
                  change(e.target.checked ? ignore.filter((s) => s !== rule) : [...ignore, rule])
                }
              />
              <button
                type="button"
                className="link"
                onClick={() => expand(expanded === path ? '' : path)}
              >
                <ChevronRight size={15} className={expanded === path ? 'turn' : ''} />
                {part}
              </button>
            </div>
            {expanded === path && <Tree {...{ root, under: path, ignore, change, t }} />}
          </div>
        )
      })}
    </div>
  )
}
export function FolderEditor({
  data,
  folder,
  t,
  close,
  refresh,
  history,
  verifyFiles,
  device: initialDevice,
  page: initialPage,
  port: initialPort,
}: Props) {
  const dialog = useRef<HTMLDialogElement>(null)
  const scroll = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = dialog.current!
    el.showModal()
    el.querySelector<HTMLButtonElement>('.tabs .selected')?.focus({ preventScroll: true })
    return () => el.close()
  }, [])

  const [root, setRoot] = useState(folder?.root || ''),
    [name, setName] = useState(folder?.name || ''),
    [p, set] = useState<Policy>(folder?.policy || defaults)
  const [error, fail] = useState(''),
    [busy, work] = useState(false),
    [page, show] = useState<string>(initialPage || 'general')
  const [device, pick] = useState(initialDevice || ''),
    [port, setPort] = useState(initialPort ?? 7445),
    [pin, probe] = useState(''),
    [verified, verify] = useState(false)
  const [patterns, edit] = useState(p.ignore.join('\n'))
  const patch = (fields: Partial<Policy>) => set({ ...p, ...fields })
  const change = (list: string[]) => {
    patch({ ignore: list })
    edit(list.join('\n'))
  }
  const run = async (fn: () => Promise<unknown>, finish = true) => {
    fail('')
    work(true)
    try {
      await fn()
      if (finish) {
        refresh()
        close()
      }
    } catch (e) {
      fail(String(e))
    } finally {
      work(false)
    }
  }
  const choose = () =>
    run(async () => {
      const path = await open({ directory: true, multiple: false })
      if (path) {
        setRoot(path)
        if (!name) setName(path.split(/[\\/]/).at(-1) || '')
      }
    }, false)
  const options = Object.values(data.network.Peer || {}).filter(
    (d) => !folder?.peers.some((p) => p.id === d.ID),
  )
  useEffect(() => {
    scroll.current?.scrollTo(0, 0)
  }, [page])
  const title = folder ? name : t('폴더 추가', 'Add folder')
  const ready = !!name.trim() && !!root
  const next = !ready ? 'general' : device && !verified ? 'share' : null
  const status = data.states.find((s) => s.name === name)
  return (
    <dialog
      ref={dialog}
      aria-label={title}
      className="modal"
      onCancel={(e) => {
        e.preventDefault()
        if (!busy) close()
      }}
    >
      <div className="between">
        <h2 className="cut">{title}</h2>
        <button className="icon" disabled={busy} onClick={close} aria-label={t('닫기', 'Close')}>
          <X />
        </button>
      </div>
      <div className="tabs" role="group" aria-label={title}>
        {[
          ['general', t('폴더 설정', 'Folder')],
          ['exclude', t('선택 동기화', 'Selection')],
          ['share', t('기기 공유', 'Sharing')],
        ].map(([k, v]) => (
          <button
            key={k}
            aria-pressed={k === page}
            className={k === page ? 'selected' : ''}
            onClick={() => show(k)}
          >
            {v}
          </button>
        ))}
      </div>
      <div className="scroll" ref={scroll}>
        {page === 'general' && (
          <>
            {folder && (
              <div className="folderTools">
                <label className="row">
                  <input
                    type="checkbox"
                    checked={!p.paused}
                    onChange={(e) => patch({ paused: !e.target.checked })}
                  />
                  {t('동기화 사용', 'Enable sync')}
                </label>
                <button
                  disabled={busy || folder.policy.paused || data.settings.paused}
                  onClick={() => verifyFiles(name)}
                >
                  {t('무결성 검사', 'Verify files')}
                </button>
                <button disabled={busy} onClick={() => history(name, !!status?.summary.conflicts)}>
                  {status?.summary.conflicts
                    ? t('충돌 보기', 'Conflicts')
                    : t('버전 기록', 'History')}
                </button>
              </div>
            )}
            <label>
              {t('로컬 폴더', 'Local folder')}
              <button className="path" disabled={!!folder} onClick={choose}>
                <FolderOpen />
                {root || t('동기화할 폴더 선택', 'Choose a folder')}
              </button>
            </label>
            <label>
              {t(
                '공유 이름 · 양쪽 기기에서 동일하게 지정',
                'Share name · use the same name on both devices',
              )}
              <input
                disabled={!!folder}
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="Projects"
              />
            </label>
            <div className="columns">
              <label>
                {t('동기화 방향', 'Direction')}
                <select
                  value={p.mode}
                  onChange={(e) => patch({ mode: e.target.value as Policy['mode'] })}
                >
                  <option value="two-way">{t('양방향', 'Two-way')}</option>
                  <option value="send-only">{t('송신 전용', 'Send only')}</option>
                  <option value="receive-only">{t('수신 전용', 'Receive only')}</option>
                </select>
              </label>
              <label>
                {t('성능 프로필', 'Performance profile')}
                <select
                  value={p.profile}
                  onChange={(e) => patch({ profile: e.target.value as Policy['profile'] })}
                >
                  <option value="performance">Performance</option>
                  <option value="balanced">Balanced</option>
                  <option value="eco">Eco</option>
                </select>
              </label>
            </div>
            <details className="advanced">
              <summary>{t('대역폭 및 버전 보관', 'Bandwidth and version limits')}</summary>
              <div className="columns">
                {(
                  [
                    ['bandwidth_kib', t('송신 KiB/s · 0 무제한', 'Send KiB/s · 0 unlimited')],
                    ['history_mib', t('버전 저장 한도 MiB', 'Version limit MiB')],
                    ['reserve_mib', t('최소 여유 공간 MiB', 'Free space reserve MiB')],
                  ] as const
                ).map(([key, label]) => (
                  <label key={key}>
                    {label}
                    <input
                      type="number"
                      min="0"
                      value={p[key]}
                      onChange={(e) => patch({ [key]: Number(e.target.value) })}
                    />
                  </label>
                ))}
              </div>
            </details>
            <label className="row">
              <input
                type="checkbox"
                checked={p.auto_eco}
                onChange={(e) => patch({ auto_eco: e.target.checked })}
              />
              {t('배터리 사용 중 Eco 모드로 자동 전환', 'Switch to Eco on battery')}
            </label>
            {folder && (
              <button
                className="link danger"
                onClick={async () => {
                  if (
                    await confirmAction(
                      t,
                      t(
                        '공유를 해제합니다. 파일과 .tailsync 버전 저장소는 유지됩니다.',
                        'Unregister this folder? Files and the .tailsync archive stay on disk.',
                      ),
                    )
                  )
                    run(() => call('remove', { name }))
                }}
              >
                <Trash2 />
                {t('공유 해제', 'Unregister')}
              </button>
            )}
          </>
        )}
        {page === 'exclude' && (
          <>
            <p>
              {t(
                '체크를 해제한 폴더는 보내거나 받지 않습니다. 기존 파일은 그대로 남습니다.',
                'Unchecked folders are excluded in both directions. Existing files stay in place.',
              )}
            </p>
            <div className="outline">
              {root ? (
                <Tree {...{ root, ignore: p.ignore, change, t }} />
              ) : (
                <button onClick={choose}>{t('폴더 선택', 'Choose folder')}</button>
              )}
            </div>
            <label>
              {t(
                '제외 경로 및 glob 패턴 · 한 줄에 하나',
                'Excluded paths and glob patterns · one per line',
              )}
              <textarea
                rows={5}
                value={patterns}
                onChange={(e) => {
                  edit(e.target.value)
                  patch({ ignore: e.target.value.split('\n').filter(Boolean) })
                }}
              />
            </label>
          </>
        )}
        {page === 'share' && (
          <>
            <p>
              {t(
                '상대 지문을 확인하고 공유 요청을 보내세요. 상대 기기에서 저장 위치를 선택하고 승인하면 동기화됩니다.',
                'Verify the fingerprint and send a request. Sync starts when the other device selects a destination and accepts.',
              )}
            </p>
            <label>
              {t('이 기기 지문', 'This device fingerprint')}
              <code>{fingerprintLines(data.identity)}</code>
            </label>
            {folder?.peers.map((peer) => {
              const reply = status?.peers[peer.id]?.share
              const pending = !!reply && reply !== 'ready'
              return (
                <div key={peer.id} className="requestPeer">
                  <div className="grow">
                    <b className="cut">{peer.name}</b>
                    {pending && <small className="orange">{decisionLabel(reply, t)}</small>}
                  </div>
                  {reply && ['declined', 'full'].includes(reply) && (
                    <button
                      disabled={busy}
                      onClick={() => run(() => engine('resend_share', { name, device: peer.id }))}
                    >
                      {t('다시 요청', 'Resend')}
                    </button>
                  )}
                  <button
                    className="link danger"
                    disabled={busy}
                    onClick={async () => {
                      if (
                        await confirmAction(
                          t,
                          peer.name +
                            ' · ' +
                            name +
                            '\n' +
                            (pending
                              ? t(
                                  '이 요청과 기기 접근 권한을 취소할까요?',
                                  'Cancel this request and remove access?',
                                )
                              : t('이 기기의 접근을 취소할까요?', 'Revoke access?')),
                        )
                      )
                        run(() => call('revoke', { name, id: peer.id }))
                    }}
                  >
                    {pending ? t('요청 취소', 'Cancel request') : t('접근 취소', 'Revoke')}
                  </button>
                  {reply === 'pending' && (
                    <small>
                      {t(
                        '상대 기기 홈의 받은 공유 요청에서 승인할 수 있습니다.',
                        'The recipient can approve from Incoming requests.',
                      )}
                    </small>
                  )}
                  {reply === 'upgrade' && (
                    <small>
                      {t(
                        '상대 기기의 TailSync를 RC3 이상으로 업데이트하세요.',
                        'Update the other device to TailSync RC3 or later.',
                      )}
                    </small>
                  )}
                </div>
              )
            })}
            <div className="row">
              <label className="grow">
                {t('상대 기기', 'Remote device')}
                <select
                  disabled={busy}
                  value={device}
                  onChange={(e) => {
                    pick(e.target.value)
                    probe('')
                    verify(false)
                  }}
                >
                  <option value="">{t('기기 선택', 'Select device')}</option>
                  {options.map((d) => (
                    <option key={d.ID} value={d.ID}>
                      {d.HostName} · {d.OS}
                    </option>
                  ))}
                </select>
              </label>
              <label style={{ width: 90 }}>
                {t('포트', 'Port')}
                <input
                  type="number"
                  value={port}
                  disabled={busy}
                  onChange={(e) => {
                    setPort(+e.target.value)
                    probe('')
                    verify(false)
                  }}
                />
              </label>
            </div>
            {device && (
              <button
                disabled={busy || !Number.isInteger(port) || port < 1 || port > 65535}
                onClick={() =>
                  run(async () => {
                    verify(false)
                    probe('')
                    probe(await call<string>('probe', { id: device, port }))
                  }, false)
                }
              >
                <ShieldCheck />
                {t('상대 지문 조회', 'Read remote fingerprint')}
              </button>
            )}
            {pin && (
              <>
                <code>{fingerprintLines(pin)}</code>
                <label className="row">
                  <input
                    type="checkbox"
                    checked={verified}
                    onChange={(e) => verify(e.target.checked)}
                  />
                  {t(
                    '상대 기기 화면의 지문과 일치합니다.',
                    'Matches the fingerprint on the other screen.',
                  )}
                </label>
              </>
            )}
          </>
        )}
      </div>
      {error && (
        <p role="alert" className="danger modalError">
          {error}
        </p>
      )}
      <div className="between footer">
        <button onClick={close} disabled={busy}>
          {t('취소', 'Cancel')}
        </button>
        <button
          className="primary"
          disabled={busy || page === next}
          onClick={() =>
            next
              ? show(next)
              : run(async () => {
                  const share = name.trim()
                  if (!folder)
                    await call('add', {
                      root,
                      name: share,
                      policy: p,
                      pairing: device ? { id: device, port, fingerprint: pin } : null,
                    })
                  else if (JSON.stringify(folder.policy) !== JSON.stringify(p))
                    await call('policy', { name: share, policy: p })
                  if (folder && device)
                    await call('pair', { name: share, id: device, port, fingerprint: pin })
                })
          }
        >
          <Check />
          {busy
            ? '…'
            : next && next !== page
              ? t('다음', 'Next')
              : device
                ? t('공유 요청 보내기', 'Send request')
                : folder
                  ? t('저장', 'Save')
                  : t('등록', 'Register')}
        </button>
      </div>
    </dialog>
  )
}
