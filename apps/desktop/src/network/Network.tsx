import { useState } from 'react'
import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { isValidPort, remotePort, sortedDevices } from '../model'
import { useFormAction } from '../useFormAction'
import { Banner, End, Field, FingerprintBox, Page, Row, Select } from '../ui/kit'

export function Network() {
  const { data, local, route, t, go, refresh, reload } = useDesktop()
  const devices = sortedDevices(data)
  const [id, select] = useState(route.device ?? devices[0]?.ID ?? '')
  const device = devices.find((d) => d.ID === id)
  const [port, change] = useState(data.settings.port)
  const [remote, changeRemote] = useState(() => route.port ?? remotePort(data, id))
  const [result, report] = useState('')
  const [fingerprint, show] = useState('')
  const { perform, busy, error } = useFormAction()
  const online = !data.error && data.network.BackendState === 'Running'
  const retry = () =>
    perform(async () => {
      report('')
      show('')
      if (!device) {
        reload()
        return
      }
      const message = await call('ping', { id })
      report(message)
      await refresh()
    })
  return (
    <Page
      title={t('네트워크 진단', 'Network diagnostics')}
      subtitle={
        result && device
          ? t('상대 기기 · ', 'Remote device · ') + device.HostName
          : t('이 기기 · ', 'This device · ') + local
      }
      tools={
        result && (
          <button className="link" disabled={busy} onClick={retry}>
            {t('다시 검사', 'Check again')}
          </button>
        )
      }
      actions={
        <End>
          {result ? (
            <button className="primary" onClick={() => go('traffic', { name: route.name })}>
              {t('전송 현황', 'Transfers')}
            </button>
          ) : (
            <button className="primary" disabled={busy} onClick={retry}>
              {t('다시 검사', 'Check again')}
            </button>
          )}
        </End>
      }
    >
      {result && device ? (
        <>
          <Banner tone="ok">{t('기기에서 응답을 받았습니다.', 'Device responded.')}</Banner>
          <Row label={device.HostName}>{t('연결됨', 'Online')}</Row>
          <Row label={t('경로', 'Route')}>
            {device.CurAddr ? t('직접 연결', 'Direct') : device.Relay || 'Tailscale'}
          </Row>
          <Row label={t('응답 시간', 'Response time')}>
            {result.match(/[\d.]+(?:ms|µs|s)\b/)?.[0] ?? result}
          </Row>
        </>
      ) : (
        <>
          <Row label="Tailscale">
            {online ? t('실행 중', 'Running') : t('연결 확인', 'Check Tailscale')}
          </Row>
          <Row label={t('수신 포트', 'Listening port')}>{data.settings.port}</Row>
          {device && (
            <Row label={device.HostName}>
              {device.Online ? t('온라인', 'Online') : t('응답 없음', 'Unreachable')}
            </Row>
          )}
          {(!online || !device?.Online) && (
            <small>
              {t(
                '상대 기기의 전원과 Tailscale 연결을 확인하세요.',
                'Check Tailscale and the remote device.',
              )}
            </small>
          )}
        </>
      )}
      {devices.length > 1 && (
        <Field label={t('상대 기기', 'Device')}>
          <Select>
            <select
              disabled={busy}
              value={id}
              onChange={(e) => {
                const next = e.target.value
                select(next)
                changeRemote(remotePort(data, next))
                report('')
                show('')
              }}
            >
              {devices.map((d) => (
                <option key={d.ID} value={d.ID}>
                  {d.HostName}
                </option>
              ))}
            </select>
          </Select>
        </Field>
      )}
      <details>
        <summary>{t('포트 설정 및 지문 조회', 'Ports and fingerprints')}</summary>
        <div className="stack">
          <Field label={t('수신 포트', 'Listening port')}>
            <span className="row">
              <input
                type="number"
                value={port || ''}
                onChange={(e) => change(Number(e.target.value))}
              />
              <button
                disabled={busy || !isValidPort(port) || port === data.settings.port}
                onClick={() =>
                  perform(async () => {
                    await call('port', { port })
                    await refresh()
                  })
                }
              >
                {t('저장', 'Save')}
              </button>
            </span>
          </Field>
          <Field label={t('상대 포트', 'Remote port')}>
            <span className="row">
              <input
                type="number"
                disabled={busy}
                value={remote || ''}
                onChange={(e) => {
                  changeRemote(Number(e.target.value))
                  show('')
                }}
              />
              <button
                disabled={!device || busy || !isValidPort(remote)}
                onClick={() => perform(async () => show(await call('probe', { id, port: remote })))}
              >
                {t('지문 조회', 'Read fingerprint')}
              </button>
            </span>
          </Field>
          {fingerprint && <FingerprintBox fingerprint={fingerprint} />}
        </div>
      </details>
      {error && <Banner tone="bad">{error}</Banner>}
    </Page>
  )
}
