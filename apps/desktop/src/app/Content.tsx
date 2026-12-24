import { isFolderView } from './useNavigation'
import { useDesktop } from './workspace'
import { Hub } from '../home/Hub'
import { DeviceDetails, Devices } from '../home/DeviceDetails'
import { Details } from '../folders/Details'
import { FolderEditor } from '../folders/FolderEditor'
import { FolderSettings, Limits } from '../folders/Limits'
import { Selection } from '../folders/Selection'
import { Sharing } from '../folders/Sharing'
import { Network } from '../network/Network'
import { Requests } from '../requests/Requests'
import { HistoryView } from '../history/HistoryView'
import { Review } from '../history/Review'
import { Transfers } from '../transfers/Transfers'
import { SettingsPage } from './Settings'

export function Content() {
  const { route, folder, status } = useDesktop()
  if (isFolderView(route))
    return folder && status ? <Details item={folder} state={status} /> : <Hub />
  switch (route.view) {
    case 'home':
      return <Hub />
    case 'add':
      return <FolderEditor />
    case 'settings':
    case 'alerts':
    case 'theme':
    case 'about':
      return <SettingsPage />
    case 'requests':
      return <Requests />
    case 'devices':
    case 'identity':
      return <Devices />
    case 'device':
      return <DeviceDetails />
    case 'network':
      return <Network />
    case 'traffic':
      return <Transfers />
    case 'history':
    case 'conflicts':
      return <HistoryView />
    case 'review':
      return <Review />
  }
  if (!folder) return <Hub />
  switch (route.view) {
    case 'edit':
      return <FolderEditor item={folder} />
    case 'limits':
      return <Limits item={folder} />
    case 'folderSettings':
      return <FolderSettings item={folder} />
    case 'selection':
      return <Selection item={folder} />
    case 'share':
      return <Sharing item={folder} />
    case 'details':
    case 'queue':
    case 'files':
      return <Hub />
  }
}
