import { invoke } from '@tauri-apps/api/core'

export type TunnelState = "Creating" | "Listening" | "Closed" | "Failed"

export type TunnelInfo = {
  id: string
  host_id: string
  local_addr: string
  remote_host: string
  remote_port: number
  state: TunnelState
  active_connections: number
  error: string | null
}

export const tunnelOpen = (hostId: string, localPort: number, remoteHost: string, remotePort: number) =>
  invoke<TunnelInfo>("tunnel_open", { hostId, localPort, remoteHost, remotePort })
export const tunnelClose = (tunnelId: string) => invoke<void>("tunnel_close", { tunnelId })
export const tunnelList = () => invoke<TunnelInfo[]>("tunnel_list")
export type HerdrBridgeInfo = {
  bridge_id: string
  tunnel: TunnelInfo
  remote_socket: string
  remote_port: number
}

export const herdrBridge = (hostId: string, localPort: number) =>
  invoke<HerdrBridgeInfo>("herdr_bridge", { hostId, localPort })
export const herdrBridgeStopById = (hostId: string, bridgeId: string) =>
  invoke<void>("herdr_bridge_stop_by_id", { hostId, bridgeId })
