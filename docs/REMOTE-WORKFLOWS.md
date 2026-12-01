# Remote development workflows

[简体中文](REMOTE-WORKFLOWS.zh-CN.md) · [User guide](USER-GUIDE.md) · [Project status](STATUS.md)

KodeWork connects your Windows desktop to an authorized Linux environment. It is useful for AI coding agents, GPU workstations and research clusters, but it is not a model host or HPC scheduler.

## 1. Persistent AI coding session

1. Check that the target is reachable over SSH. Use a verified host fingerprint and an authentication method permitted by the owner.
2. Set the workstation's default remote directory to your project. If the host has tmux or Herdr installed, choose that runtime.
3. Start the tool you normally use on the remote machine from the terminal. Keep API credentials in the tool's approved secret store or the institution's secret management system; never put them into KodeWork Actions, logs, public issues or source code.
4. For a tmux fallback, run:

   ```bash
   tmux new -As research
   ```

5. Detach with the configured tmux prefix and d (default Ctrl+B, then d). Disconnect KodeWork; reconnect to the same host and attach to the session. Verify the session name, working directory and live process.

A persistent shell survives a client disconnect only while its host and session are alive. It is not protection against server reboot, wall-time expiry, scheduler termination or data loss. Commit code and save checkpoints independently.

## 2. Research/HPC cluster

| Need | Suggested workflow |
| --- | --- |
| Connect to a login node | Use the institutional network, approved Tailscale route, or SSH jump host |
| Run long GPU/CPU jobs | Submit through the cluster's documented scheduler; do not run prohibited compute on login nodes |
| Inspect a scheduled job | Use the scheduler's own job ID and status; for Slurm, if installed, `squeue -u "$USER"` |
| Reopen an interactive workspace | Use tmux/Herdr only on a host and within a time allocation where the cluster policy permits |
| Transfer large artifacts | Use the permitted data-transfer path and KodeWork SFTP where authorized; verify checksums |

Keep a separate workstation for each distinct host identity and route. A jump host and the target are independently authenticated. Do not reuse target credentials on the bastion or bypass a host-key warning.

## 3. Recover safely

- A transport loss does not prove that a remote job ended or succeeded. Check the remote session and scheduler status before retrying a command that has side effects.
- Reattach rather than starting a duplicate agent or training run; verify the project directory and job/run identity first.
- Transfer pause/resume is not a substitute for a backup. For important outputs, compare the checksum of the same file on both ends.
- For Web Preview, use explicit loopback SSH forwarding. Do not expose research services or notebooks publicly without the host owner's permission.
- Report a reproducible failure with a release tag, route type, sanitized steps and the observed state. Never share private infrastructure, keys, private terminal output or actual research data.

## Acceptance checklist

- [ ] SSH works through the intended authorized route, with the correct identity.
- [ ] Terminal and file access work in the intended project directory.
- [ ] A persistent session can be detached and reattached.
- [ ] Scheduler job state, if applicable, is independently checked.
- [ ] Sensitive credentials and files remain outside public diagnostics.

These are user checks, not a claim of cluster-wide testing. See [Troubleshooting](TROUBLESHOOTING.md) and [Support](../SUPPORT.md).
