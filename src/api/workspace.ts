import { invoke } from '@tauri-apps/api/core'

export type Snippet = {
  id: string
  name: string
  text: string
  sort_order: number
}

export const snippetList = () => invoke<Snippet[]>('snippet_list')
export const snippetSave = (snippet: Snippet) => invoke<void>('snippet_save', { snippet })
export const snippetDelete = (snippetId: string) => invoke<boolean>('snippet_delete', { snippetId })

export type Project = {
  id: string
  host_id: string
  name: string
  remote_cwd: string
  preferred_runtime: "Tmux" | "Herdr" | "PlainShell"
}

export type Action = {
  id: string
  project_id: string
  name: string
  command: string
  mode: "Interactive" | "Quick" | "Background"
  cwd: string | null
  timeout_ms: number | null
  danger_level: "Safe" | "Review" | "Dangerous"
  confirmation: "Never" | "OnDangerous" | "Always"
  env: Record<string, string>
}

export type RunOutcome = {
  disposition: 'Completed' | 'BackgroundStarted' | 'InteractiveDispatched'
  exit_code: number | null
  stdout_preview: string
  stderr_preview: string
  output_bytes: number
  remote_session_ref: string | null
}

export type RunStatus = 'Created' | 'Confirming' | 'Queued' | 'Running' | 'Succeeded' | 'Failed' | 'Cancelled' | 'TimedOut' | 'Interrupted' | 'Unknown'
export type Run = {
  id: string
  action_id: string | null
  host_id: string
  project_id: string | null
  action_name: string
  command_snapshot: string
  mode: 'Interactive' | 'Quick' | 'Background'
  cwd_snapshot: string | null
  status: RunStatus
  started_at_ms: number | null
  finished_at_ms: number | null
  exit_code: number | null
  remote_session_ref: string | null
  stdout_preview: string
  stderr_preview: string
  output_bytes: number
  last_reconciled_at_ms: number | null
}

export const projectList = (hostId: string) => invoke<Project[]>('project_list', { hostId })
export const projectSave = (project: Project) => invoke<void>('project_save', { project })
export const projectDelete = (projectId: string) => invoke<boolean>('project_delete', { projectId })
export const actionList = (projectId: string) => invoke<Action[]>('action_list', { projectId })
export const actionSave = (action: Action) => invoke<void>('action_save', { action })
export const actionDelete = (actionId: string) => invoke<boolean>('action_delete', { actionId })
export const runAction = (hostId: string, action: Action, confirmed: boolean) =>
  invoke<RunOutcome>('run_action', { hostId, action, confirmed })
export const runList = (actionId?: string, limit = 50, hostId?: string) =>
  invoke<Run[]>('run_list', { actionId: actionId ?? null, hostId: hostId ?? null, limit })
export const runReconcile = (hostId: string) => invoke<number>('run_reconcile', { hostId })
