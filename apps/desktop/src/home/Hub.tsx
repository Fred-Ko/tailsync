import { OpenDirectory } from '../folders/OpenDirectory'
import { RemoveFolderButton } from '../folders/RemoveFolder'
import { useEffect, useState } from 'react'
import { Settings, ShieldAlert } from 'lucide-react'
import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { englishCount } from '../language'
import {
  indexLabel,
  modeName,
  stateText,
  shareState,
  decisionLabel,
  progressText,
  type Folder,
  type Status,
} from '../model'
import { amount } from '../ui/format'
import { Banner, End, FolderIcon, Page, Row } from '../ui/kit'
import { literalPattern } from '../folders/patterns'
import { Transfers } from '../transfers/Transfers'

export function Hub() {
  const { data, folder, status, t, route, go } = useDesktop()
  if (!folder) {
    const request = data.settings.inbox?.[0]
    if (route.name)
      return (
        <Page
          title={route.name}
          actions={
            <End>
              <button onClick={() => go('home')}>{t('내 폴더', 'My folders')}</button>
            </End>
          }
        >
          <small>{t('폴더 상태를 기다리는 중', 'Waiting for status')}</small>
        </Page>
      )
    return (
      <Page
        title={t('내 폴더', 'My folders')}
        subtitle={t('등록된 공유 폴더 0개', '0 shared folders')}
        actions={
          <End>
            {request ? (
              <button className="primary" onClick={() => go('requests')}>
                {t('받은 요청 보기', 'View requests')}
              </button>
            ) : (
              <button className="primary" onClick={() => go('add')}>
                {t('폴더 추가', 'Add folder')}
              </button>
            )}
          </End>
        }
      >
        <div className="center">
          <FolderIcon size={62} />
          <h2>
            {request
              ? t('공유할 폴더가 도착했습니다', 'A folder has been shared with you')
              : t('첫 폴더를 추가하세요', 'Add your first folder')}
          </h2>
          <small>
            {request
              ? request.device.name + ' · ' + request.share
              : t(
                  '다른 기기와 동기화할 폴더를 선택하세요.',
                  'Choose a folder to sync with your other devices.',
                )}
          </small>
        </div>
      </Page>
    )
  }
  if (!status)
    return (
      <Page title={folder.name} tools={<OpenDirectory name={folder.name} />}>
        <small>{t('상태를 기다리는 중', 'Waiting for status')}</small>
      </Page>
    )
  if (
    (status.active || status.scanning || folder.policy.paused || data.settings.paused) &&
    !status.summary.review &&
    !route.message &&
    folder.peers.length > 0
  )
    return <Transfers inline />
  return <FolderSummary item={folder} state={status} />
}

function FolderSummary({ item, state }: { item: Folder; state: Status }) {
  const { go, t, data, route, local, run, pause } = useDesktop()
  const { name, root, peers, policy } = item
  const { summary } = state
  const review = summary.review
  const [children, setChildren] = useState<string[]>()
  useEffect(() => {
    if (!peers.length) return
    let live = true
    call('tree', { root, under: '' }).then(
      (list) => {
        if (live) setChildren(list.children)
      },
      () => {
        if (live) setChildren(undefined)
      },
    )
    return () => {
      live = false
    }
  }, [root, peers.length, summary.revision])
  const paired = peers.length > 0
  const peer = peers[0]
  const decision = shareState(state)
  const excluded = children?.filter((part) => policy.ignore.includes(literalPattern(part))) ?? []
  const label = stateText(t, item, state, data)[0]
  const subtitle = !paired
    ? t('공유 기기 없음', 'Unpaired')
    : excluded.length
      ? t('선택 동기화 사용 중', 'Selective sync active')
      : [local, ...peers.map((d) => d.name)].join(' · ')
  const params = { name }
  const paused = data.settings.paused || policy.paused
  const action = review ? (
    <button className="primary" onClick={() => go('review', params)}>
      {t('목록 검토', 'Review list')}
    </button>
  ) : summary.conflicts ? (
    <button className="primary" onClick={() => go('conflicts', params)}>
      {t('충돌 보기', 'Resolve conflicts')}
    </button>
  ) : !paired || decision ? (
    <button className="primary" onClick={() => go('share', params)}>
      {decision ? t('요청 관리', 'Requests') : t('기기 공유', 'Share folder')}
    </button>
  ) : paused ? (
    <button className="primary" onClick={() => pause(item)}>
      {t('재개', 'Resume')}
    </button>
  ) : state.error || data.error || Object.values(state.peers).some((p) => p.error) ? (
    <button className="primary" onClick={() => go('network', { name, device: peer?.id })}>
      {t('네트워크 진단', 'Network diagnostics')}
    </button>
  ) : (
    <button
      className="primary"
      onClick={() => go(excluded.length ? 'folderSettings' : 'selection', params)}
    >
      {excluded.length ? t('폴더 설정', 'Folder settings') : t('선택 동기화', 'Selective sync')}
    </button>
  )
  return (
    <Page
      title={name}
      subtitle={subtitle}
      tools={
        <>
          <OpenDirectory name={name} />
          <button
            className="icon"
            title={t('폴더 설정', 'Folder settings')}
            onClick={() => go('folderSettings', params)}
          >
            <Settings />
          </button>
        </>
      }
      actions={
        <>
          <RemoveFolderButton item={item} />
          <End>{action}</End>
        </>
      }
    >
      {route.message && <Banner tone="ok">{route.message}</Banner>}
      {review ? (
        <>
          <Banner tone="warn">
            {review.reason === 'incoming-delete'
              ? t('받은 삭제 요청', 'Incoming deletion request')
              : t('변경 검토 필요', 'Review required')}{' '}
            · {review.count}
          </Banner>
          {review.sample.slice(0, 3).map((path) => (
            <span className="cut" key={path}>
              {path}
            </span>
          ))}
        </>
      ) : !paired ? (
        <>
          <Row label={t('경로', 'Path')}>{root}</Row>
          <Row label={t('확인한 파일', 'Indexed')}>
            {t(`${summary.files.toLocaleString()}개`, englishCount(summary.files, 'file')) +
              ' · ' +
              amount(summary.bytes)}
          </Row>
          <Row label={t('공유 상태', 'Sharing')} accent>
            {progressText(state, t) || t('기기 선택 대기', 'Waiting for a device')}
          </Row>
        </>
      ) : (
        <>
          {peer && (
            <div className="row">
              <strong className="grow cut">{peer.name}</strong>
              <i className={'dot ' + (state.peers[peer.id]?.connected ? 'ok' : 'muted')} />
              <small>{decision ? decisionLabel(decision, t) : label}</small>
            </div>
          )}
          {excluded.length ? (
            <>
              <Row label={t('동기화 대상', 'Included')}>
                {children?.filter((v) => !excluded.includes(v)).join(', ') || '—'}
              </Row>
              <Row label={t('제외 경로', 'Excluded')}>{excluded.join(', ')}</Row>
            </>
          ) : (
            <>
              <Row label={t('동기화 방향', 'Direction')}>{modeName(policy.mode, t)}</Row>
              <Row label={t('하위 폴더', 'Subfolders')}>
                {children
                  ? t(`전체 ${children.length}개`, englishCount(children.length, 'folder'))
                  : '—'}
              </Row>
              <Row label={t('제외 규칙', 'Exclusions')}>
                {t(`${policy.ignore.length}개`, englishCount(policy.ignore.length, 'rule'))}
              </Row>
            </>
          )}
        </>
      )}
      {state.error && <Banner tone="bad">{state.error}</Banner>}
      {summary.conflicts > 0 && (
        <button className="link bad" onClick={() => go('conflicts', params)}>
          <ShieldAlert />
          {t('충돌', 'Conflicts')} {summary.conflicts}
        </button>
      )}
      {paired && !review && (
        <button className="link" onClick={() => run(() => call('open', params))}>
          {indexLabel(data, t)}
        </button>
      )}
    </Page>
  )
}
