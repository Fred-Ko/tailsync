import type { Data, Folder, Status } from '../contracts'

export function waitingForPeer(data: Data, folder: Folder, state: Status) {
  return (
    !!data.error ||
    folder.peers.some(
      (peer) =>
        state.peers[peer.id]?.error ||
        Object.values(data.network.Peer ?? {}).some((d) => d.ID === peer.id && !d.Online),
    )
  )
}

// 연결이 끊긴 시점의 마지막 관측값만 보존한다. 새 세션의 진행량이나 완료 기록과 섞지 않는다.
export function retainPosition(previous: Data | undefined, next: Data): Data {
  if (!previous) return next
  const folders = new Map(next.settings.folders.map((folder) => [folder.name, folder]))
  const before = new Map(previous.settings.folders.map((folder) => [folder.name, folder]))
  const states = new Map(previous.states.map((state) => [state.name, state]))
  return {
    ...next,
    states: next.states.map((state) => {
      const folder = folders.get(state.name)
      const old = states.get(state.name)
      const saved = before.get(state.name)
      if (!folder || !saved || !old?.transfers?.length || state.transfers?.length || state.active)
        return state
      if (saved.root !== folder.root || saved.anchor !== folder.anchor) return state
      if (!waitingForPeer(next, folder, state) && !folder.policy.paused && !next.settings.paused)
        return state
      const transfers = old.transfers.filter(
        (file) => !file.peer || folder.peers.some((p) => p.id === file.peer),
      )
      return { ...state, transfers }
    }),
  }
}
