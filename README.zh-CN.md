<p align="center">
  <img src="docs/assets/readme/hero.svg" alt="KodeWork — 本地优先的远程开发工作台" width="100%">
</p>

<h1 align="center">KodeWork</h1>

<p align="center"><strong>为 AI 编程、科研服务器与私有 Linux 主机打造的持久化远程开发工作台。</strong></p>

<p align="center">
  <a href="https://github.com/likangmax/KodeWork/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/likangmax/KodeWork?display_name=tag&amp;labelColor=273442&amp;color=BA5947"></a>
  <a href="https://github.com/likangmax/KodeWork/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/likangmax/KodeWork/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <img alt="Windows 10/11 x64" src="https://img.shields.io/badge/desktop-Windows%2010%2F11%20x64-42586B?labelColor=273442">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-187F71?labelColor=273442"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong>
</p>

<p align="center">
  <a href="https://github.com/likangmax/KodeWork/releases/latest"><strong>下载 Windows 版</strong></a>
  · <a href="docs/USER-GUIDE.zh-CN.md">快速上手</a>
  · <a href="docs/README.md">文档中心</a>
  · <a href="ROADMAP.md">路线图</a>
  · <a href="https://github.com/likangmax/KodeWork/issues/new/choose">问题反馈</a>
</p>

## 远程开发，不必每次从头开始

KodeWork 将 Windows 桌面连接到你自己的 Linux 主机、工作站或科研服务器，支持 SSH 直连、Tailscale 和 SSH 跳板机。使用终端、管理文件、上传素材，并在本地断开后重新进入持久化的 **tmux** 或 **Herdr** 会话。只要具备授权的私有网络路径，远程主机无需直接暴露公网 IP。

**本地优先：** KodeWork 是桌面客户端，不是云端控制平面或 AI 模型服务。实际工具和任务由你选择的主机与基础设施运行；目标主机仍须通过 SSH 身份验证。

> **下载状态：** 已发布的桌面版本是 Windows 10/11 x64 MSI。源码可能领先于最新公开安装包；Linux/macOS 的可移植 Rust 检查不代表原生桌面版已发布。详见[项目状态](docs/STATUS.md)和[发布矩阵](docs/RELEASE-MATRIX.md)。

<p align="center">
  <img src="docs/assets/readme/workspace-terminal.png" width="100%" alt="KodeWork 工作区与合成数据的远程终端会话">
</p>

| 远程文件与传输 | 工作站配置 |
| :---: | :---: |
| <img src="docs/assets/readme/files-transfers.png" alt="使用合成项目文件的 SFTP 工作区与传输状态"> | <img src="docs/assets/readme/workstation-config.png" alt="使用虚构用户名与文档示例地址的工作站设置"> |

*由实际应用界面渲染的合成数据示例，不包含真实主机、凭据、私人文件或终端输出。*

## 能够完成什么

| 使用场景 | KodeWork |
| --- | --- |
| 远程 AI 编程 | SSH/PTY、分屏终端、重连、tmux/Herdr 会话恢复 |
| 科研与 HPC 访问 | 私有网络、跳板机、远程项目目录与会话 |
| 文件与素材 | SFTP 流式传输，暂停、恢复、重试、取消，显式上传图片/PDF |
| 本地与远程开发 | Windows PowerShell/CMD/WSL、项目 Actions、Runs 与 SSH 隧道 |
| 远程应用预览 | 显式的本地回环端口转发与 Web Preview |
| 保持控制权 | SSH Host Key 核验、原生凭据处理边界、中英文界面 |

科研集群使用规范及任务持久化边界，见[AI 编程与科研工作流](docs/REMOTE-WORKFLOWS.zh-CN.md)。KodeWork 不替代集群调度器，不保证主机故障后任务仍然运行，也不自行提供 AI 模型。

## 快速开始

1. 从 [GitHub Releases](https://github.com/likangmax/KodeWork/releases/latest) 下载当前 **Windows x64 MSI**，按照[使用指南](docs/USER-GUIDE.zh-CN.md)核对校验和与相应版本的签名证据。
2. 启动 KodeWork，选择简体中文或 English。MSI 安装向导本身尚未本地化。
3. 添加工作站：Linux 地址、用户名、SSH 认证方式与默认远程目录。先使用可用的 SSH 路径，再按需配置 Tailscale 或跳板机。
4. 连接时通过可信渠道独立核对 SSH Host Key 指纹，并检查终端输入和文件浏览。
5. 若远程主机已安装 tmux/Herdr，进入持久会话，断开后验证能否重新进入。

完整说明：[中文使用指南](docs/USER-GUIDE.zh-CN.md) · [English guide](docs/USER-GUIDE.md) · [故障排查](docs/TROUBLESHOOTING.md)。

## 可靠性不仅仅是显示“已连接”

| 边界 | 项目检查或执行的机制 |
| --- | --- |
| SSH 信任 | 未知 Host Key 显式确认；已知密钥变化或信任存储读取失败时拒绝连接 |
| 凭据 | 原生安全处理边界，不将密码作为普通前端/SQLite/日志状态 |
| 会话状态 | 原生传输代次和重连所有权；无法证实的 Run 结果保持 Unknown |
| 文件完整性 | 流式分阶段传输、恢复前缀核验、目标与源文件检查 |
| CI | 前端、Windows Rust、依赖/安全、release profile 桌面构建、真实 OpenSSH、Linux/macOS 可移植核心 |
| 发布信任 | 版本绑定更新签名与 Authenticode 策略；公开更新服务须独立验证 |

[架构说明](docs/ARCHITECTURE.md) · [验证报告](docs/VERIFICATION.md) · [安全策略](SECURITY.md)。CI 通过或源码更新本身不代表新版本已经发布。

## 文档导航

| 我想… | 推荐入口 |
| --- | --- |
| 安装、连接、配置 | [中文使用指南](docs/USER-GUIDE.zh-CN.md)、[English guide](docs/USER-GUIDE.md) |
| 使用 AI 编程或科研服务器 | [远程工作流](docs/REMOTE-WORKFLOWS.zh-CN.md) |
| 解决使用问题 | [故障排查](docs/TROUBLESHOOTING.md)、[支持策略](SUPPORT.md) |
| 了解当前能力 | [项目状态](docs/STATUS.md)、[发布矩阵](docs/RELEASE-MATRIX.md)、[更新日志](docs/CHANGELOG.md) |
| 贡献或审查代码 | [贡献指南](CONTRIBUTING.md)、[架构说明](docs/ARCHITECTURE.md) |
| 维护、性能测试或发布 | [维护手册](docs/MAINTAINER-PLAYBOOK.md)、[Windows 测试矩阵](docs/TEST-MATRIX-WINDOWS.md) |
| 了解发展方向 | [路线图](ROADMAP.md)、[跨平台路线图](docs/CROSS-PLATFORM-ROADMAP.md) |

## 开发与贡献

应用基于 React、xterm.js 和 Tauri 2；Rust 核心负责会话状态、SSH/SFTP、传输、凭据边界与原生平台适配器。详见[架构说明](docs/ARCHITECTURE.md)与 [ADR](docs/adr/)。

原生桌面开发需要 Windows 10/11 x64、Rust 1.98.0（MSVC）、Node.js 24+ 及 Tauri 开发依赖。在干净的源码目录执行：

```powershell
npm ci
npm run dev           # 浏览器界面预览，不包含原生 SSH 或凭据能力
npm run desktop       # Tauri 原生开发
npm run lint
npm run check:docs
npm run test:frontend
npm run build
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

提交 PR 前请阅读[贡献指南](CONTRIBUTING.md)。欢迎范围明确、测试充分的改进。

- **crates/** — Rust 核心、领域、传输与适配器
- **src-tauri/** — 原生桌面壳与类型化 IPC
- **src/** — React 用户界面
- **docs/** 与 **scripts/** — 指南、构建与验证工具

## 社区与开源协议

[社区讨论](https://github.com/likangmax/KodeWork/discussions) · [问题反馈](https://github.com/likangmax/KodeWork/issues/new/choose) · [支持策略](SUPPORT.md) · [贡献指南](CONTRIBUTING.md)

不要在公开 Issue 中发布凭据、私有主机信息或漏洞详情。疑似安全问题请通过[安全策略](SECURITY.md)中的私下报告渠道处理。

项目采用 [MIT License](LICENSE)。内置 Tailscale 组件遵循上游 BSD-3-Clause License，详见[第三方版权与许可证说明](docs/THIRD-PARTY-NOTICES.md)。
