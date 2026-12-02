/// <reference types="node" />
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const root = fileURLToPath(new URL('../../', import.meta.url))
const apiDir = join(root, 'src', 'api')
const commandDir = join(root, 'src-tauri', 'src', 'commands')
const requiredCommands = [
  "action_delete",
  "action_list",
  "action_save",
  "answer_host_key",
  "answer_keyboard_interactive",
  "autostart_status",
  "clipboard_copy_text",
  "clipboard_paste",
  "close_pane",
  "connect_host",
  "delete_host",
  "disconnect_host",
  "herdr_agents",
  "herdr_attach",
  "herdr_bridge",
  "herdr_bridge_stop_by_id",
  "herdr_detect",
  "list_hosts",
  "local_terminal_capabilities",
  "local_terminal_close",
  "local_terminal_open",
  "local_terminal_resize",
  "local_terminal_subscribe",
  "local_terminal_write",
  "open_pane",
  "pending_host_key_requests",
  "pending_keyboard_interactive_requests",
  "prepare_host_network",
  "project_delete",
  "project_list",
  "project_save",
  "resize_pty",
  "run_action",
  "run_list",
  "run_reconcile",
  "save_host",
  "save_host_password",
  "save_tailscale_auth_key",
  "send_input",
  "session_runtime_subscribe",
  "session_state",
  "session_subscribe",
  "set_autostart",
  "sftp_cancel",
  "sftp_download",
  "sftp_dropped_events",
  "sftp_list",
  "sftp_pause",
  "sftp_resume",
  "sftp_subscribe",
  "sftp_upload",
  "snippet_delete",
  "snippet_list",
  "snippet_save",
  "tailscale_runtime_info",
  "tailscale_status",
  "tmux_kill",
  "tmux_list",
  "tmux_new",
  "tunnel_close",
  "tunnel_list",
  "tunnel_open",
  "yazi_attach",
  "yazi_available"
]

describe('IPC compatibility contract', () => {
  it('keeps the original native command names registered and implemented once', () => {
    const shell = readFileSync(join(root, 'src-tauri', 'src', 'lib.rs'), 'utf8')
    const registered = [...shell.matchAll(/^\s+commands::(?:\w+::)*(\w+),$/gm)].map((match) => match[1])
    const implemented = readdirSync(commandDir)
      .filter((file) => file.endsWith('.rs'))
      .flatMap((file) => [...readFileSync(join(commandDir, file), 'utf8').matchAll(/^#\[tauri::command\]\r?\n(?:pub\(crate\) )?(?:async )?fn (\w+)/gm)].map((match) => match[1]))
    expect(new Set(registered).size).toBe(registered.length)
    expect(registered.sort()).toEqual(implemented.sort())
    expect(registered).toEqual(expect.arrayContaining(requiredCommands))
  })

  it('maps every literal renderer invocation to an implemented native command', () => {
    const shell = readFileSync(join(root, 'src-tauri', 'src', 'lib.rs'), 'utf8')
    const registered = new Set([...shell.matchAll(/^\s+commands::(?:\w+::)*(\w+),$/gm)].map((match) => match[1]))
    const calls = readdirSync(apiDir).filter((file) => file.endsWith('.ts') && !file.includes('.test.'))
      .flatMap((file) => [...readFileSync(join(apiDir, file), 'utf8').matchAll(/(?:invoke(?:<[^'\n]+?>)?|subscribeChannel)\(\s*['"](\w+)['"]/g)].map((match) => match[1]))
    expect(new Set(calls).size).toBeGreaterThanOrEqual(62)
    expect(calls.filter((command) => !registered.has(command))).toEqual([])
  })
})
