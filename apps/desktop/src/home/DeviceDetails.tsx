import { useState } from 'react'
import { useDesktop } from '../app/workspace'
import { isValidPort, remotePort, sortedDevices, sharesByDevice } from '../model'
import { Field, Page, FolderIcon, End } from '../ui/kit'
import { DeviceIcon } from './DeviceIcon'
import { copyFingerprint } from '../app/useActions'
import { Identity } from './Identity'

export function Devices() {
  const { data, t, go, local, notice, run, route } = useDesktop()
  const peers = sortedDevices(data)
  const counts = sharesByDevice(data.settings.folders)
  if (route.view === 'identity')
    return (
      <Page title={t('내 지문', 'My fingerprint')} subtitle={local}>
        <Identity data={data} t={t} copy={() => copyFingerprint(data, t, run)} />
      </Page>
    )
  return (
    <Page
      title={t('기기 목록', 'Devices')}
      subtitle={local}
      actions={
        <>
          <button
            onClick={() => go('identity')}
            title={t('이 기기 인증서 지문 보기', 'Show my certificate fingerprint')}
          >
            {t('내 지문', 'My fingerprint')}
          </button>
          <button onClick={() => copyFingerprint(data, t, run)}>
            {notice === t('기기 지문을 복사했습니다.', 'Fingerprint copied.')
              ? t('복사됨', 'Copied')
              : t('지문 복사', 'Copy fingerprint')}
          </button>
          <End>
            <button className="primary" onClick={() => go('requests')}>
              {t('받은 요청', 'Incoming') + ' · ' + (data.settings.inbox?.length ?? 0)}
            </button>
          </End>
        </>
      }
    >
      {peers.length ? (
        <div className="scroll stack">
          {peers.map((d) => (
            <button className="peerLine" key={d.ID} onClick={() => go('device', { device: d.ID })}>
              <DeviceIcon os={d.OS} />
              <strong className="cut grow">{d.HostName}</strong>
              <small>{(counts.get(d.ID) ?? 0) + t('개 공유', ' shared')}</small>
              <i className={'dot ' + (d.Online ? 'ok' : 'muted')} />
              <small>{d.Online ? t('연결됨', 'Online') : t('오프라인', 'Offline')}</small>
            </button>
          ))}
        </div>
      ) : (
        <button onClick={() => go('network')}>{t('네트워크 확인', 'Check network')}</button>
      )}
    </Page>
  )
}

export function DeviceDetails() {
  const { data, t, go, route } = useDesktop()
  const d = sortedDevices(data).find((p) => p.ID === route.device)
  const [port, change] = useState(() => remotePort(data, route.device))
  if (!d)
    return (
      <Page title={t('내 기기', 'Devices')}>
        {t('기기를 찾을 수 없습니다.', 'Device unavailable.')}
      </Page>
    )
  const valid = isValidPort(port)
  return (
    <Page
      title={d.HostName}
      subtitle={[d.OS, d.TailscaleIPs?.[0]].filter(Boolean).join(' · ')}
      actions={
        <>
          <button disabled={!valid} onClick={() => go('network', { device: d.ID, port })}>
            {t('네트워크 진단', 'Diagnostics')}
          </button>
          <End>
            <button
              className="primary"
              disabled={!valid}
              onClick={() => go('add', { device: d.ID, port })}
            >
              {t('새 폴더 추가', 'Add folder')}
            </button>
          </End>
        </>
      }
    >
      <Field label={t('상대 포트', 'Remote port')}>
        <input
          type="number"
          min={1}
          max={65535}
          value={port || ''}
          onChange={(e) => change(Number(e.target.value))}
        />
      </Field>
      <hr />
      <small>{t('공유할 폴더를 선택하세요.', 'Choose a folder to share.')}</small>
      <div className="stack scroll">
        {data.settings.folders.map((f) => {
          const paired = f.peers.some((peer) => peer.id === d.ID)
          return (
            <button
              className="peerLine"
              disabled={!valid}
              key={f.name}
              onClick={() => go('share', { name: f.name, device: paired ? undefined : d.ID, port })}
            >
              <FolderIcon />
              <span className="grow cut">{f.name}</span>
              <small>{paired ? t('공유 중', 'Shared') : t('공유', 'Share')}</small>
            </button>
          )
        })}
      </div>
    </Page>
  )
}
