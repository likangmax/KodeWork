# KodeWork roadmap

KodeWork is an actively developed `0.x` project. This roadmap describes public direction without turning planned work into release-date promises.

For exact capability **today**, use [`docs/STATUS.md`](docs/STATUS.md) and [`docs/RELEASE-MATRIX.md`](docs/RELEASE-MATRIX.md) as the source of truth. For installable binaries, use [GitHub Releases](https://github.com/likangmax/KodeWork/releases); the source tree can be ahead of the latest published installer.

## Current release scope

- **Desktop release:** Windows 10/11 x64 MSI
- **Portable core:** selected Rust crates are continuously checked on Windows, Linux, and macOS
- **Remote targets:** Linux hosts reachable through direct SSH, Tailscale, fallback addresses, or an SSH jump host
- **Durable sessions:** tmux and Herdr integration
- **Files and assets:** SFTP browsing/transfers plus screenshot/image/PDF paste workflows
- **Local terminals:** PowerShell, Command Prompt, and WSL on Windows

Passing cross-platform Rust CI does **not** mean macOS or Linux desktop packages are released. Native packaging, signing, installation, GUI smoke tests, sidecars, and release assets must pass on each platform before support is claimed.

## Now — reliability, release readiness, and contributor experience

The immediate focus is making the existing Windows remote-development loop more reliable, easier to verify, and easier to contribute to.

### Release and repository maintenance

- complete the evidence needed for the next stable Windows release without weakening updater-signature or Authenticode gates;
- keep GitHub Releases as the distribution source of truth and avoid source-version/release ambiguity;
- keep the required `rust` status context dependent on both Windows Rust validation and the dependency/security policy gate;
- keep release/workflow paths explicitly owned and third-party Actions pinned to full commit SHAs;
- keep ordinary automated dependency updates behind a cooldown while allowing security updates to surface immediately.

### Open-source project presentation

- keep the README product tour current, sanitized, and based on synthetic infrastructure only;
- keep README, support, security, contribution, release, and documentation pages consistent;
- keep a small set of well-scoped contributor tasks instead of a speculative backlog;
- document current limitations alongside shipped capabilities.

### Accessibility and frontend quality

Modal accessible-name coverage has a regression test, React lifecycle/hook lint warnings are kept at zero, and the document language follows the selected application language. Continue improving keyboard navigation and accessibility semantics as individual workspace surfaces evolve.

### Connection and recovery

- reduce time-to-first-useful connection feedback;
- keep reconnect behavior deterministic after transient network loss;
- improve recovery coverage around sleep/resume and application restart;
- preserve fail-closed SSH host-key and credential behavior while improving diagnostics.

### Terminal and transfer performance

- keep terminal rendering responsive during large output and multi-pane use;
- measure and improve large-file SFTP throughput;
- continue hardening pause/resume/retry/cancel and destination-conflict behavior;
- avoid performance changes that weaken transfer integrity or observability.

Contribution-ready work is tracked in [GitHub Issues](https://github.com/likangmax/KodeWork/issues). Tasks suitable for a first contribution are labeled `good first issue` when appropriate.

## Next — product polish and verification depth

These are directions, not committed release dates.

- expand native Windows acceptance coverage for installer, upgrade/uninstall, sleep/resume, scaling, CJK/IME, clipboard, and long-running sessions;
- improve keyboard navigation and accessibility semantics across workspace surfaces;
- add targeted regression/integration tests around high-risk state transitions;
- profile startup, terminal, reconnect, and transfer hot paths before optimizing them;
- improve troubleshooting output while keeping secrets and private terminal/file content out of durable diagnostics;
- improve release notes and evidence so public claims are easy to trace back to code, tests, and artifacts.

## Later — distribution and additional platforms

### Windows distribution

- establish and continuously verify a trusted Authenticode signing path for stable public releases;
- publish and probe a public updater manifest/service before claiming automatic updates are available;
- keep updater signing and Authenticode as separate trust layers.

### macOS and Linux desktop

KodeWork will only call a desktop platform supported after the native target has evidence for:

1. build/package creation;
2. required sidecars and platform adapters;
3. install/launch/uninstall smoke tests;
4. native GUI and terminal behavior;
5. signing/notarization requirements where applicable;
6. release assets and documentation.

Portable Rust checks are useful groundwork, but are not substitutes for native acceptance. See [`docs/CROSS-PLATFORM-ROADMAP.md`](docs/CROSS-PLATFORM-ROADMAP.md) for technical exploration.

## How roadmap items become releases

A roadmap item is not considered shipped because code exists or a unit test passes. User-visible claims should be backed by the relevant evidence:

- automated tests for deterministic logic;
- native Windows testing for desktop/GUI behavior;
- protected real-network testing for SSH/Tailscale/jump-host behavior when required;
- release workflow/artifact evidence for packaging, signing, and distribution claims.

Known gaps remain visible as `not tested`, `not available`, or `not released` until the corresponding evidence exists.

## Non-goals

- KodeWork is not a hosted control plane or account service;
- platform support is not inferred from compilation alone;
- security guarantees do not extend beyond the documented threat model;
- release dates are not promised before the required engineering and release evidence exists;
- trust, signing, and CI boundaries are not weakened for release convenience.

To propose a change, use the [feature request form](https://github.com/likangmax/KodeWork/issues/new/choose) or [GitHub Discussions](https://github.com/likangmax/KodeWork/discussions). For help, see [`SUPPORT.md`](SUPPORT.md). For vulnerabilities, follow [`SECURITY.md`](SECURITY.md) instead of opening a public issue.

## Research and AI development workflows

Prioritize reliable remote agent and research-server sessions over adding unrelated features: verify session reattach, scheduler-aware recovery, durable project directories and checksummed transfers without treating a shell as a cluster scheduler. See [remote workflows](docs/REMOTE-WORKFLOWS.md) and [维护与科研工作流](docs/REMOTE-WORKFLOWS.zh-CN.md). Measure startup, transfer and recovery against a fixed baseline using the [maintainer playbook](docs/MAINTAINER-PLAYBOOK.md). This is a direction, not a claim of newly shipped agent or HPC integration.
