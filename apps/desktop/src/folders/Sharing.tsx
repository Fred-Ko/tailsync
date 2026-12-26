import { useState } from 'react'
import { call, engine } from '../api'
import { useDesktop } from '../app/workspace'
import { confirmAction } from '../confirm'
import { DeviceIcon } from '../home/DeviceIcon'
import { decisionLabel, remotePort, sortedDevices, type Folder, type Policy } from '../model'
import { Banner, Check, End, Field, FingerprintBox, Page, Row, Select } from '../ui/kit'
import { useFormAction } from '../useFormAction'
import { usePairing } from './usePairing'

export function Sharing({
  item,
  draft,
  cancel,
}: {
  item: Folder
  draft?: Policy
  cancel?: () => void
}) {
  const { route, data, status, t, refresh, go, back } = useDesktop()
  const options = sortedDevices(data).filter((d) => !item.peers.some((peer) => peer.id === d.ID))
  const initial = route.device ?? options[0]?.ID ?? ''
  const target = usePairing(initial, route.port ?? remotePort(data, initial), t)
  const {
    id,
    port,
    proof,
    changeDevice,
    changePort,
    canProbe,
    readFingerprint,
    confirmFingerprint,
    pairing,
  } = target
  const { busy, error, perform } = useFormAction()
  const [sent, setSent] = useState('')
  const name = item.name
  const host =
    options.find((d) => d.ID === id)?.HostName ?? item.peers.find((p) => p.id === id)?.name ?? id
  const decision = status?.peers[id]?.share
  const choose = (device: string) => changeDevice(device, remotePort(data, device))
  const revoke = (device: string) =>
    perform(async () => {
      if (
        !(await confirmAction(
          t,
          t(
            '이 기기의 공유 요청과 접근 권한을 취소할까요?',
            'Revoke this device’s request and access?',
          ),
        ))
      )
        return
      await call('revoke', { name, id: device })
      await refresh()
      go('home', { name })
    })
  if (sent) {
    const accepted = decision === 'ready' || status?.peers[id]?.connected
    return (
      <Page
        title={accepted ? name : t('공유 요청 보냄', 'Request sent')}
        subtitle={name + ' → ' + host}
        actions={
          <End>
            {accepted ? (
              <button className="primary" onClick={() => go('traffic', { name })}>
                {t('전송 현황', 'Transfers')}
              </button>
            ) : (
              <button className="destructive" disabled={busy} onClick={() => revoke(sent)}>
                {t('요청 취소', 'Cancel request')}
              </button>
            )}
          </End>
        }
      >
        {accepted ? (
          <Banner tone="ok">
            {host + t('에서 요청을 승인했습니다.', ' accepted the request.')}
          </Banner>
        ) : (
          <div className="center">
            <DeviceIcon os={data.network.Peer?.[id]?.OS} />
            <h2>
              {decision && decision !== 'pending'
                ? decisionLabel(decision, t)
                : t('승인 대기 중', 'Awaiting approval')}
            </h2>
            <small>
              {t(
                '상대 기기에서 요청을 승인하면 동기화가 시작됩니다.',
                'Sync starts when the other device accepts.',
              )}
            </small>
          </div>
        )}
        {error && <Banner tone="bad">{error}</Banner>}
      </Page>
    )
  }
  if (proof)
    return (
      <Page
        title={t('기기 확인', 'Verify device')}
        subtitle={
          host +
          t(
            ' · 상대 기기에서 지문을 열어 대조하세요.',
            ' · Compare with the fingerprint on the remote device.',
          )
        }
        actions={
          <>
            <button disabled={busy} onClick={() => changeDevice(id)}>
              {t('취소', 'Cancel')}
            </button>
            <End>
              <button
                disabled={!pairing || busy}
                className="primary"
                onClick={() =>
                  perform(async () => {
                    if (!pairing) return
                    await call('pair', { name, ...pairing, ...(draft && { policy: draft }) })
                    setSent(id)
                    await refresh()
                  })
                }
              >
                {t('공유 요청 보내기', 'Send request')}
              </button>
            </End>
          </>
        }
      >
        <FingerprintBox fingerprint={proof.fingerprint} />
        <Check checked={proof.verified} disabled={busy} change={confirmFingerprint}>
          {t('64자리 전체가 일치합니다.', 'All 64 digits match.')}
        </Check>
        <Row label={t('공유 폴더', 'Shared folder')}>{name}</Row>
        {error && <Banner tone="bad">{error}</Banner>}
      </Page>
    )
  return (
    <Page
      title={t('기기 공유', 'Share folder')}
      subtitle={name + t(' · 공유할 기기를 선택하세요.', ' · Choose a device.')}
      actions={
        <>
          <button className="link" onClick={cancel ?? back}>
            {t('취소', 'Cancel')}
          </button>
          <End>
            <button
              className="primary"
              disabled={busy || !canProbe || !options.some((d) => d.ID === id)}
              onClick={() => perform(readFingerprint)}
            >
              {t('상대 지문 조회', 'Read remote fingerprint')}
            </button>
          </End>
        </>
      }
    >
      <div className="scroll stack">
        {item.peers.map((peer) => {
          const reply = status?.peers[peer.id]?.share
          return (
            <div className="row" key={peer.id}>
              <DeviceIcon
                os={Object.values(data.network.Peer ?? {}).find((d) => d.ID === peer.id)?.OS}
              />
              <strong className="grow cut">{peer.name}</strong>
              <small>{reply ? decisionLabel(reply, t) : t('공유 중', 'Shared')}</small>
              {reply && ['full', 'declined', 'stale'].includes(reply) && (
                <button
                  disabled={busy}
                  onClick={() =>
                    perform(async () => {
                      await engine('resend_share', { name, device: peer.id })
                      await refresh()
                    })
                  }
                >
                  {t('다시 요청', 'Resend')}
                </button>
              )}
              <button className="link bad" disabled={busy} onClick={() => revoke(peer.id)}>
                {reply && reply !== 'ready'
                  ? t('요청 취소', 'Cancel request')
                  : t('접근 취소', 'Revoke')}
              </button>
            </div>
          )
        })}
        {options.map((d) => (
          <button className="peerLine" key={d.ID} disabled={busy} onClick={() => choose(d.ID)}>
            <DeviceIcon os={d.OS} />
            <strong className="grow cut">{d.HostName}</strong>
            <i className={'dot ' + (d.Online ? 'ok' : 'muted')} />
            <small>{d.Online ? t('연결됨', 'Online') : t('오프라인', 'Offline')}</small>
          </button>
        ))}
        {!options.length && (
          <small>{t('공유할 수 있는 다른 기기가 없습니다.', 'No other devices available.')}</small>
        )}
      </div>
      <hr />
      <Field label={t('상대 기기', 'Remote device')}>
        <Select>
          <select value={id} disabled={busy} onChange={(e) => choose(e.target.value)}>
            {!options.length && <option value="">{t('기기 선택', 'Select device')}</option>}
            {options.map((d) => (
              <option key={d.ID} value={d.ID}>
                {d.HostName}
              </option>
            ))}
          </select>
        </Select>
      </Field>
      <Field label={t('포트', 'Port')}>
        <input
          type="number"
          min="1"
          max="65535"
          disabled={busy}
          value={port || ''}
          onChange={(e) => changePort(Number(e.target.value))}
        />
      </Field>
      {error && <Banner tone="bad">{error}</Banner>}
    </Page>
  )
}
