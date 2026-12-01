<p align="center">
  <img src="docs/assets/readme/hero.svg" alt="KodeWork — local-first remote development workbench" width="100%">
</p>

<h1 align="center">KodeWork</h1>

<p align="center"><strong>A durable remote development workbench for AI coding, research servers, and private Linux hosts.</strong></p>

<p align="center">
  <a href="https://github.com/likangmax/KodeWork/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/likangmax/KodeWork?display_name=tag&amp;labelColor=273442&amp;color=BA5947"></a>
  <a href="https://github.com/likangmax/KodeWork/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/likangmax/KodeWork/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <img alt="Windows 10/11 x64" src="https://img.shields.io/badge/desktop-Windows%2010%2F11%20x64-42586B?labelColor=273442">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-187F71?labelColor=273442"></a>
</p>

<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="https://github.com/likangmax/KodeWork/releases/latest"><strong>Download for Windows</strong></a>
  · <a href="docs/USER-GUIDE.md">Quick start</a>
  · <a href="docs/README.md">Docs</a>
  · <a href="ROADMAP.md">Roadmap</a>
  · <a href="https://github.com/likangmax/KodeWork/issues/new/choose">Feedback</a>
</p>

## Work remotely without starting over

KodeWork connects a Windows desktop to your own Linux machine, workstation or research server over SSH, with direct routes, Tailscale or an SSH jump host. Open terminals and files, transfer assets, and reattach to persistent **tmux** or **Herdr** sessions after a local disconnect. The host does not need a public IP when an authorized private route exists.

**Local-first:** KodeWork is a desktop client, not a hosted control plane or AI model provider. Your chosen host and infrastructure run the actual tools and jobs; SSH still verifies the target identity.

> **Download status:** Windows 10/11 x64 MSI is the released desktop target. The source tree may be ahead of the latest published binary; Linux/macOS portable Rust checks are not native desktop releases. See [project status](docs/STATUS.md) and [release matrix](docs/RELEASE-MATRIX.md).

<p align="center">
  <img src="docs/assets/readme/workspace-terminal.png" width="100%" alt="KodeWork workspace with a synthetic remote terminal session">
</p>

| Remote files and transfers | Workstation setup |
| :---: | :---: |
| <img src="docs/assets/readme/files-transfers.png" alt="SFTP workspace with synthetic project files and transfer status"> | <img src="docs/assets/readme/workstation-config.png" alt="Workstation settings with synthetic user and documentation-range addresses"> |

*Actual application UI rendered with synthetic example data. No real host, credentials, private files or terminal output are shown.*

## What you can do

| Workflow | KodeWork |
| --- | --- |
| Remote AI coding | SSH/PTY, split terminals, reconnect, tmux/Herdr attach |
| Research and HPC access | Private routes, jump hosts, remote project folders and sessions |
| Files and assets | SFTP streaming; pause, resume, retry and cancel; explicit image/PDF upload |
| Local and remote development | Windows PowerShell/CMD/WSL, project Actions, Runs and SSH tunnels |
| Preview a remote app | Explicit loopback port forwarding and Web Preview |
| Stay in control | SSH host-key verification, native secret handling, English/Chinese UI |

For research-cluster policies and job/session boundaries, see [AI coding and research workflows](docs/REMOTE-WORKFLOWS.md). KodeWork does not replace a cluster scheduler, promise that a job survives host failure, or run a model by itself.

## Quick start

1. Download the current **Windows x64 MSI** from [GitHub Releases](https://github.com/likangmax/KodeWork/releases/latest). Verify the checksum and review the signing evidence for that release as described in the [user guide](docs/USER-GUIDE.md).
2. Launch KodeWork and choose English or 简体中文. The MSI wizard itself is not localized yet.
3. Add a workstation: Linux address, username, SSH authentication and default remote directory. Start with a working SSH route; add Tailscale or a jump host only as needed.
4. Connect and independently verify the SSH host-key fingerprint. Check terminal input and Files.
5. If tmux/Herdr is installed on the host, attach to a persistent session, disconnect and verify that you can reattach.

Full instructions: [English guide](docs/USER-GUIDE.md) · [中文指南](docs/USER-GUIDE.zh-CN.md) · [Troubleshooting](docs/TROUBLESHOOTING.md).

## Built for reliability, not just a connected label

| Boundary | What the project checks or enforces |
| --- | --- |
| SSH trust | Unknown host keys require an explicit decision; changed known keys and trust-store failures fail closed |
| Credentials | Native secret-handling boundaries; no ordinary renderer/SQLite/log password storage |
| Session state | Native transport generation and reconnect ownership; ambiguous Run outcomes remain Unknown |
| File integrity | Streamed, staged transfers; resume prefix and destination/source checks |
| CI | Frontend, Windows Rust, security/dependency, release-profile desktop build, real OpenSSH, portable Linux/macOS core |
| Release trust | Version-bound updater signatures and Authenticode policy; public update hosting must be independently verified |

[Architecture](docs/ARCHITECTURE.md) · [Verification report](docs/VERIFICATION.md) · [Security policy](SECURITY.md). CI or source-code changes do not, by themselves, establish a new release.

## Documentation

| I want to… | Start here |
| --- | --- |
| Install, connect, configure | [User guide](docs/USER-GUIDE.md), [中文指南](docs/USER-GUIDE.zh-CN.md) |
| Use AI coding or research servers | [Remote workflows](docs/REMOTE-WORKFLOWS.md) |
| Solve a problem | [Troubleshooting](docs/TROUBLESHOOTING.md), [Support](SUPPORT.md) |
| Understand current capabilities | [Status](docs/STATUS.md), [Release matrix](docs/RELEASE-MATRIX.md), [Changelog](docs/CHANGELOG.md) |
| Contribute or review code | [Contributing](CONTRIBUTING.md), [Architecture](docs/ARCHITECTURE.md) |
| Maintain, benchmark or release | [Maintainer playbook](docs/MAINTAINER-PLAYBOOK.md), [Windows test matrix](docs/TEST-MATRIX-WINDOWS.md) |
| See future directions | [Roadmap](ROADMAP.md), [Cross-platform roadmap](docs/CROSS-PLATFORM-ROADMAP.md) |

## Develop and contribute

The app uses React, xterm.js and Tauri 2, with a Rust core that owns session state, SSH/SFTP, transfers, secret boundaries and native platform adapters. See the [architecture](docs/ARCHITECTURE.md) and [ADRs](docs/adr/).

Native desktop development requires Windows 10/11 x64, Rust 1.98.0 (MSVC), Node.js 24+ and Tauri prerequisites. From a clean checkout:

```powershell
npm ci
npm run dev           # browser UI preview; no native SSH or secrets
npm run desktop       # native Tauri development
npm run lint
npm run check:docs
npm run test:frontend
npm run build
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a PR. Small, well-tested changes are welcome.

- **crates/** — Rust core, domain, transports and adapters
- **src-tauri/** — native shell and typed IPC
- **src/** — React user interface
- **docs/** and **scripts/** — guides, build and verification tooling

## Community and license

[Discussions](https://github.com/likangmax/KodeWork/discussions) · [Issue forms](https://github.com/likangmax/KodeWork/issues/new/choose) · [Support](SUPPORT.md) · [Contributing](CONTRIBUTING.md)

Never post credentials, private host information or vulnerability details in public issues. Use the private reporting route in [SECURITY.md](SECURITY.md).

Licensed under the [MIT License](LICENSE). Bundled Tailscale components retain their upstream BSD-3-Clause license; see [third-party notices](docs/THIRD-PARTY-NOTICES.md).
