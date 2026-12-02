import { invoke } from '@tauri-apps/api/core'

export type TmuxSession = {
  name: string
  windows: number
  attached: number
  created: string
}

export type HerdrAgentInfo = {
  name: string | null
  kind: string | null
  status: string | null
  workspace_id: string | null
  pane_id: string | null
}

export type HerdrAgentStatus =
  | 'Unknown' | 'Idle' | 'Working' | 'Blocked' | 'Done'

export const tmuxList = (hostId: string) => invoke<TmuxSession[]>("tmux_list", { hostId })
export const tmuxNew = (hostId: string, name: string) => invoke<void>("tmux_new", { hostId, name })
export const tmuxKill = (hostId: string, name: string) => invoke<void>("tmux_kill", { hostId, name })
export const herdrDetect = (hostId: string) => invoke<string>("herdr_detect", { hostId })
export const herdrAgents = (hostId: string) => invoke<HerdrAgentInfo[]>("herdr_agents", { hostId })
export const herdrAttach = (hostId: string) => invoke<void>("herdr_attach", { hostId })

export const agentStatusLabel = (info: HerdrAgentInfo): HerdrAgentStatus => {
  const raw = info.status ?? ""
  if (raw === 'idle') return 'Idle'
  if (raw === 'working') return 'Working'
  if (raw === 'blocked') return 'Blocked'
  if (raw === 'done') return 'Done'
  return 'Unknown'
}

export const yaziAttach = (hostId: string) => invoke<void>('yazi_attach', { hostId })
