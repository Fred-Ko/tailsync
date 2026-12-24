import { ArrowDown, ArrowUp } from 'lucide-react'
import { useDesktop } from '../app/workspace'
import { amount } from './format'

export function StatusBar({ title, detailed = false }: { title: string; detailed?: boolean }) {
  const { data, t, offline, go, rates, folder } = useDesktop()
  const online = !offline && !data.error && data.network.BackendState === 'Running'
  const speed = rates.at(-1)
  const peer = Object.values(data.network.Peer ?? {}).find((d) => d.ID === folder?.peers[0]?.id)
  const connection = (
    <button
      className="link connection"
      onClick={() => go('network', { name: folder?.name, device: peer?.ID })}
    >
      <i className={'dot ' + (online && (!detailed || !peer || peer.Online) ? 'ok' : 'warn')} />
      {detailed && peer
        ? peer.HostName +
          ' · ' +
          (!peer.Online
            ? t('오프라인', 'Offline')
            : peer.CurAddr
              ? t('직접 연결', 'Direct')
              : peer.Relay || t('연결됨', 'Connected'))
        : 'Tailscale · ' + (online ? t('연결됨', 'Connected') : t('연결 대기', 'Waiting'))}
    </button>
  )
  return (
    <footer className="statusBar">
      {detailed ? (
        <>
          <button className="link" onClick={() => go('devices')}>
            {t('공유 폴더', 'Folders')} {data.settings.folders.length} · {t('기기', 'Devices')}{' '}
            {(folder?.peers.length ?? 0) + 1}
          </button>
          <button className="link speed" onClick={() => go('traffic', { name: folder?.name })}>
            <ArrowUp className="accent" />
            {amount(speed?.up ?? 0)}/s
            <ArrowDown className="ok" />
            {amount(speed?.down ?? 0)}/s
          </button>
          {connection}
        </>
      ) : (
        <>
          {connection}
          <button className="link cut" onClick={() => go('home')}>
            TailSync / {title}
          </button>
        </>
      )}
    </footer>
  )
}
