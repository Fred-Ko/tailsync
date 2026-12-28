import { useState } from 'react'
import { modeName, type Policy, type ShareRequest } from '../model'
import { Banner, Check, End, Field, FingerprintBox, FolderIcon, Page, Row, Select } from '../ui/kit'
import { useRequest, type RequestProps } from './useRequest'

type Step = 'summary' | 'destination' | 'verify' | 'inspect' | 'decline'
export function RequestDetails(
  props: RequestProps & { requests: ShareRequest[]; select: (id: string) => void },
) {
  const { t, request, existing, requests } = props
  const form = useRequest(props)
  const [step, show] = useState<Step>('summary')
  const {
    host,
    direction,
    matching,
    checked,
    check,
    modes,
    select,
    path,
    destination,
    choose,
    approve,
    decline,
    busy,
    error,
  } = form
  const next = (step: Step) => () => show(step)
  const reject = (
    <button disabled={busy} onClick={next('decline')}>
      {t('거절', 'Decline')}
    </button>
  )
  const previous = (s: Step) => (
    <button disabled={busy} onClick={next(s)}>
      {t('이전', 'Previous')}
    </button>
  )
  const problem = error && <Banner tone="bad">{error}</Banner>
  if (step === 'decline')
    return (
      <Page
        title={t('이 요청을 거절할까요?', 'Decline this request?')}
        subtitle={t('공유 폴더가 추가되지 않습니다.', 'No shared folder will be added.')}
        actions={
          <>
            <button disabled={busy} onClick={next('summary')}>
              {t('취소', 'Cancel')}
            </button>
            <End>
              <button className="destructive" disabled={busy} onClick={decline}>
                {t('요청 거절', 'Decline request')}
              </button>
            </End>
          </>
        }
      >
        <Row label={t('보낸 기기', 'Sender')}>{host}</Row>
        <Row label={t('공유 이름', 'Share name')}>{request.share}</Row>
        <small>
          {t(
            '다시 공유하려면 상대방이 새 요청을 보내야 합니다.',
            'The sender will need to send a new request.',
          )}
        </small>
        {problem}
      </Page>
    )
  if (step === 'destination')
    return (
      <Page
        title={request.share + t(' 저장 위치', ' destination')}
        subtitle={host + t('에서 받은 공유 요청', ' · Incoming request')}
        actions={
          <>
            {previous('summary')}
            <End>
              <button
                className="primary"
                disabled={!destination || !matching || busy}
                onClick={next('verify')}
              >
                {t('다음', 'Next')}
              </button>
            </End>
          </>
        }
      >
        <Field label={t('저장할 폴더', 'Destination')}>
          <button
            className="input"
            disabled={busy || !!existing}
            onClick={choose}
            title={destination}
          >
            {existing?.root ?? (path || t('저장할 폴더 선택', 'Choose a folder'))}
          </button>
        </Field>
        <Field label={t('동기화 방향', 'Direction')}>
          <Select>
            <select
              value={direction}
              disabled={!!existing || busy}
              onChange={(e) => select(e.target.value as Policy['mode'])}
            >
              {(existing ? [direction] : modes).map((m) => (
                <option value={m} key={m}>
                  {modeName(m, t)}
                </option>
              ))}
            </select>
          </Select>
        </Field>
        {existing && (
          <small>
            {t(
              '승인하면 같은 이름의 기존 폴더에 이 기기를 추가합니다.',
              'Approval adds this device to your existing folder.',
            )}
          </small>
        )}
        {!matching ? (
          <Banner tone="warn">
            {t(
              '기존 폴더의 동기화 방향이 요청과 맞지 않습니다.',
              'The existing folder direction is incompatible.',
            )}
          </Banner>
        ) : (
          <small>
            {direction === 'receive-only'
              ? t(
                  '이 기기의 변경 사항은 상대 기기로 보내지 않습니다.',
                  'Local changes will not be sent.',
                )
              : t(
                  '기존 파일도 상대 기기로 전송될 수 있습니다.',
                  'Existing files may be sent to the other device.',
                )}
          </small>
        )}
        {problem}
      </Page>
    )
  if (step === 'inspect' || step === 'verify') {
    const inspecting = step === 'inspect'
    return (
      <Page
        title={inspecting ? t('보낸 기기 확인', 'Verify sender') : t('공유 승인', 'Accept share')}
        subtitle={
          inspecting ? host + ' · ' + request.share : request.share + ' · ' + modeName(direction, t)
        }
        actions={
          inspecting ? (
            <>
              {reject}
              <End>
                <button className="primary" disabled={!checked} onClick={next('destination')}>
                  {t('요청 검토', 'Review request')}
                </button>
              </End>
            </>
          ) : (
            <>
              {previous('destination')}
              <End>
                <button
                  className="primary"
                  disabled={busy || !matching || !checked || !destination}
                  onClick={approve}
                >
                  {t('공유 승인', 'Accept share')}
                </button>
              </End>
            </>
          )
        }
      >
        <FingerprintBox fingerprint={request.fingerprint} />
        <Check checked={checked} change={check} disabled={busy}>
          {t(
            '보낸 기기의 인증서 지문과 일치합니다.',
            'All 64 digits match the sender’s certificate fingerprint.',
          )}
        </Check>
        {inspecting ? (
          <Banner tone="warn">
            {t(
              '지문이 다르면 공유를 승인하지 마세요.',
              'Do not approve if the fingerprints differ.',
            )}
          </Banner>
        ) : (
          <>
            <Row label={t('저장 위치', 'Destination')}>{destination}</Row>
            <small>
              {direction === 'receive-only'
                ? t('이 폴더의 기존 파일이 변경될 수 있습니다.', 'Existing files may change.')
                : t(
                    '선택한 폴더의 파일이 상대 기기에도 전송됩니다.',
                    'The selected folder will be shared with this device.',
                  )}
            </small>
          </>
        )}
        {problem}
      </Page>
    )
  }
  return (
    <Page
      title={t('받은 공유 요청', 'Incoming requests')}
      subtitle={t('새 요청 ', 'New requests · ') + requests.length + t('건', '')}
      actions={
        <>
          {reject}
          <End>
            <button className="primary" onClick={next('destination')}>
              {t('요청 검토', 'Review request')}
            </button>
          </End>
        </>
      }
    >
      {requests.length > 1 ? (
        <Field label={t('받은 공유 요청', 'Incoming requests')}>
          <Select>
            <select value={request.id} onChange={(e) => props.select(e.target.value)}>
              {requests.map((r) => (
                <option value={r.id} key={r.id}>
                  {r.device.name + ' · ' + r.share}
                </option>
              ))}
            </select>
          </Select>
        </Field>
      ) : (
        <div className="row">
          <FolderIcon size={42} />
          <h2>
            <bdi>{request.share}</bdi>
          </h2>
        </div>
      )}
      <Row label={t('보낸 기기', 'Sender')}>
        <bdi>{host}</bdi>
      </Row>
      <Row label={t('동기화 방향', 'Direction')}>{modeName(request.mode, t)}</Row>
      <div className="row">
        <small>
          {t('보낸 사람을 알고 있는지 확인하세요.', 'Make sure you recognize the sender.')}
        </small>
        <button className="link" onClick={next('inspect')}>
          {t('지문 확인', 'Verify fingerprint')}
        </button>
      </div>
      {existing && !matching && (
        <small className="warn">
          {t('기존 폴더와 방향이 다릅니다.', 'The existing folder direction is incompatible.')}
        </small>
      )}
    </Page>
  )
}
