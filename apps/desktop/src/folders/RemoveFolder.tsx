import { Minus } from 'lucide-react'
import { useRef, useState } from 'react'
import { call } from '../api'
import { confirmAction } from '../confirm'
import type { Folder, T } from '../model'
import { useDesktop } from '../app/workspace'
import type { Navigation } from '../app/useNavigation'
import type { useActions } from '../app/useActions'

export function useFolderRemoval(
  t: T,
  { run, say }: ReturnType<typeof useActions>,
  go: Navigation['go'],
  refresh: () => Promise<void>,
) {
  const pending = useRef(false)
  const [removing, setRemoving] = useState(false)
  const removeFolder = async ({ name, root, anchor }: Folder) => {
    if (pending.current) return
    pending.current = true
    try {
      await run(async () => {
        if (!anchor)
          throw new Error(
            t(
              '폴더 등록 정보를 새로고침한 뒤 다시 시도하세요.',
              'Refresh the folder list and try again.',
            ),
          )
        const confirmed = await confirmAction(
          t,
          [
            name,
            root,
            '',
            t(
              '이 기기에서 이 폴더의 동기화를 중지하고 공유 목록에서 제거합니다.',
              'Stop syncing this folder and remove it from the shared folders on this device.',
            ),
            t(
              '원본 파일과 버전 기록은 그대로 유지됩니다.',
              'Local files and version history will be kept.',
            ),
          ].join('\n'),
          { title: t('공유 폴더 제거', 'Remove shared folder'), accept: t('제거', 'Remove') },
        )
        if (!confirmed) return
        setRemoving(true)
        await call('remove', { name, anchor })
        await refresh()
        go('home')
        say(t('공유 폴더에서 제거했습니다. ', 'Removed from shared folders. ') + name)
      })
    } finally {
      pending.current = false
      setRemoving(false)
    }
  }
  return { removing, removeFolder }
}

export function RemoveFolderButton({
  item,
  icon = false,
  disabled = false,
}: {
  item: Folder
  icon?: boolean
  disabled?: boolean
}) {
  const { t, removing, removeFolder } = useDesktop()
  const label = t('공유 폴더 제거', 'Remove shared folder')
  return (
    <button
      type="button"
      className={icon ? 'icon' : 'removeFolder'}
      disabled={disabled || removing}
      title={label + ' · ' + item.name}
      aria-label={icon ? label + ' · ' + item.name : label}
      onClick={() => void removeFolder(item)}
    >
      {icon ? <Minus /> : label}
    </button>
  )
}
