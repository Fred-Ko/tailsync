import { useState } from 'react'
import { call, type Pairing } from '../api'
import { isValidPort, type T } from '../model'

type Target = {
  id: string
  port: number
  proof?: { fingerprint: string; verified: boolean }
}

export function usePairing(initialDevice: string, initialPort: number, t: T) {
  const [target, setTarget] = useState<Target>({ id: initialDevice, port: initialPort })
  const { id, port, proof } = target
  const canProbe = !!id && isValidPort(port)
  const changeDevice = (id: string, nextPort = port) => setTarget({ id, port: nextPort })
  const changePort = (port: number) => setTarget({ id, port })
  const readFingerprint = async () => {
    if (!canProbe) return
    const requested = { id, port }
    setTarget(requested)
    const fingerprint = await call('probe', requested)
    if (!/^[0-9a-f]{64}$/i.test(fingerprint))
      throw new Error(
        t(
          '올바른 인증서 지문을 받지 못했습니다.',
          'The device returned an invalid certificate fingerprint.',
        ),
      )
    // 조회를 시작한 뒤 대상이 한 번이라도 바뀌었다면 예전 응답을 폐기한다.
    setTarget((current) =>
      current === requested ? { ...requested, proof: { fingerprint, verified: false } } : current,
    )
  }
  const confirmFingerprint = (verified: boolean) => {
    if (proof) setTarget({ id, port, proof: { ...proof, verified } })
  }
  const pairing: Pairing | null =
    canProbe && proof?.verified ? { id, port, fingerprint: proof.fingerprint } : null
  return {
    id,
    port,
    proof,
    changeDevice,
    changePort,
    canProbe,
    readFingerprint,
    confirmFingerprint,
    pairing,
  }
}
