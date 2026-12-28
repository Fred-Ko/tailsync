import { useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import { engine } from '../api'
import { compatibleModes, type Folder, type Policy, type ShareRequest, type T } from '../model'
import { useFormAction } from '../useFormAction'

export type RequestProps = {
  request: ShareRequest
  t: T
  done: (accepted: boolean) => Promise<void>
  existing?: Folder
}

export function useRequest({ request: r, t, done, existing }: RequestProps) {
  const modes = compatibleModes(r.mode)
  const [mode, select] = useState<Policy['mode']>(modes[0])
  const [path, setPath] = useState(''),
    [checked, check] = useState(false)
  const { busy, error, perform } = useFormAction()
  const destination = existing?.root ?? path
  const direction = existing?.policy.mode ?? mode
  const matching = modes.includes(direction)
  const host = r.device.name || r.device.id
  const choose = () =>
    perform(async () => {
      const dir = await open({
        directory: true,
        multiple: false,
        title: t('저장할 폴더 선택', 'Choose a local folder'),
      })
      if (dir) setPath(dir)
    })
  const approve = () =>
    perform(async () => {
      if (!destination || !checked || !matching) return
      if (existing && !existing.anchor)
        throw new Error(t('기존 폴더를 확인할 수 없습니다.', 'Cannot identify this folder.'))
      await engine('accept_share', {
        id: r.id,
        fingerprint: r.fingerprint,
        mode: direction,
        path: existing ? null : path,
        existing: existing?.anchor ?? null,
      })
      await done(true)
    })
  const decline = () =>
    perform(async () => {
      await engine('decline_share', { id: r.id })
      await done(false)
    })
  return {
    host,
    direction,
    matching,
    checked,
    check,
    modes,
    mode,
    select,
    path,
    destination,
    choose,
    approve,
    decline,
    busy,
    error,
  }
}
