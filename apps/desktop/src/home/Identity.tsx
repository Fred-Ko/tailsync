import { memo } from 'react'
import { QRCodeSVG } from 'qrcode.react'
import { Copy } from 'lucide-react'
import { fingerprintLines, type T, type Data } from '../model'

export const Fingerprint = memo(function Fingerprint({
  value,
  large = false,
}: {
  value: string
  large?: boolean
}) {
  return (
    <QRCodeSVG
      value={value}
      minVersion={5}
      marginSize={4}
      level="M"
      size={large ? 180 : 90}
      fgColor="#16181c"
      bgColor="#fff"
      aria-hidden="true"
    />
  )
})

export function Identity({ data, copy, t }: { data: Data; copy: () => void; t: T }) {
  return (
    <section className="panel identity">
      <Fingerprint value={data.identity} large />
      <h2>{data.network.Self?.HostName || 'TailSync'}</h2>
      <p>
        {t(
          '상대 기기에 표시되는 지문과 64자리 전체를 대조하세요. QR에는 이 기기의 공개 인증서 지문만 들어 있습니다.',
          'Compare all 64 digits on the other device. This QR only contains the public certificate fingerprint.',
        )}
      </p>
      <code>{fingerprintLines(data.identity)}</code>
      <button className="primary" onClick={copy}>
        <Copy />
        {t('지문 복사', 'Copy fingerprint')}
      </button>
    </section>
  )
}
