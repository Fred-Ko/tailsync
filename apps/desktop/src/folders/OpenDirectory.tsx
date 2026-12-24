import { FolderOpen } from 'lucide-react'
import { call } from '../api'
import { useDesktop } from '../app/workspace'
import { fileManager } from '../app/window'

export function OpenDirectory({ name, under = '' }: { name: string; under?: string }) {
  const { t, run } = useDesktop()
  const label =
    fileManager === 'finder'
      ? t('Finder에서 열기', 'Open in Finder')
      : fileManager === 'explorer'
        ? t('탐색기에서 열기', 'Open in File Explorer')
        : t('파일 관리자에서 열기', 'Open in file manager')
  return (
    <button
      type="button"
      className="openDirectory"
      title={label + ' · ' + (under ? name + '/' + under : name)}
      aria-label={label}
      onClick={() => run(() => call('show_directory', { name, under }))}
    >
      <FolderOpen aria-hidden="true" />
      <span>{label}</span>
    </button>
  )
}
