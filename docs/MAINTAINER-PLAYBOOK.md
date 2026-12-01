# Maintainer playbook

This is a repeatable acceptance and maintenance checklist, not evidence that every step has already passed. See [Project status](STATUS.md), [Verification report](VERIFICATION.md), [Release matrix](RELEASE-MATRIX.md) and [Windows test matrix](TEST-MATRIX-WINDOWS.md) for observed evidence and boundaries.

## 1. Stable release readiness

Before creating a stable tag, record the exact commit and candidate version. Review the [CI workflow](../.github/workflows/ci.yml) and [release workflow](../.github/workflows/release.yml) without disabling any required gate.

| Gate | Required evidence |
| --- | --- |
| Source | Reviewed commit on main; frontend, Windows Rust, portable Rust, dependency/security, desktop build and real SSH checks pass |
| Versions | Tag, npm package, Tauri config and workspace crate versions agree |
| Installer | Install, launch, upgrade from the latest previously published MSI, and uninstall on a disposable Windows runner |
| Signing | The existing trusted updater key is available securely; MSI signature binds the candidate version; Authenticode signer is valid and expected |
| Distribution | Exact immutable MSI, signature and SHA-256 manifest; release notes distinguish new changes from known gaps |
| Update service | Public HTTPS manifest and artifact are deployed; old/new platform aliases agree; signature, version and installed-client migration are independently verified |

Release credentials belong in the protected release environment or authorized signing service. Never generate a replacement updater key merely to get a green release; existing clients trust the key embedded in the installed app. A throwaway key used in disposable install acceptance cannot establish production trust.

The current installer scope remains Windows x64. The [Install acceptance workflow](../.github/workflows/install-acceptance.yml) checks package migration with its own test key; it is not production signing or live updater evidence.

For a candidate produced under the current release policy, verify the production channel with the expected version (replace the example version with the actual candidate):

```powershell
./scripts/verify-release.ps1 -LatestJsonUrl 'https://updates.kodework.dev/stable/latest.json' -ExpectedVersion '0.2.4'
```

Run only after authorized deployment; require a valid Authenticode result and confirm the expected signer through your trusted release process. No version or signing claim follows from this example command alone.

For a local rehearsal after staging a signed test channel, serve it with [serve-update-channel.mjs](../scripts/serve-update-channel.mjs) and use the documented loopback verification path. Do not expose this development server to the public internet. Supply any TLS passphrase through a secure environment rather than the process command line.

## 2. Reliability and performance

Use a clean, disposable Windows VM/profile with no live terminal, transfer, installer or agent work. The startup script deliberately terminates its test-owned process; do not run it on a daily-use instance that has unsaved work.

```powershell
./scripts/measure-startup.ps1 -Runs 10 -IdleSampleSeconds 3
./scripts/run-soak-matrix.ps1 -Hours 1 -IncludeLargeTransfer
```

Use the same build profile, VM, power mode, CPU/memory resources, host route and synthetic fixtures when comparing two commits. Record OS, executable hash, commit, sample count, timeouts/failures and results. The startup script reports time to main window (not full session readiness) and process RSS (not total WebView memory).

| Scenario | Measurement / acceptance |
| --- | --- |
| Cold start | p50/p95 time to main window; no silently dropped failed runs |
| Idle memory | RSS and, separately, process-tree memory if measured |
| Large directory | 100,000 synthetic rows: bounded visible + overscan window, no missing partially visible row |
| Terminal | Concurrent panes, split/resize, CJK/IME, reconnect and output under load |
| SFTP | Same synthetic file and route, throughput, pause/resume/retry/cancel and matching final SHA-256 |
| Session recovery | A-B-A switching, two overlapping same-host connection requests, rejected connect, sleep/resume, no stale panes or orphaned transport |
| Installer migration | Exact previous and candidate artifacts; upgrade, launch and uninstall without losing expected local configuration |

### Reproducible virtual-window microbenchmark

Run on Node 24 with `npm run benchmark:virtualization`. It checks every deterministic scroll position for 1,000, 10,000, 100,000 and 1,000,000 synthetic entries, then records 15 timing samples of 20,000 calculations per fixture. The JSON report under `test-results/benchmarks/virtualization.json` includes the exact commit, runner environment, workload, raw timings, p50/p95 and maximum rendered window. CI also checks its measurement helpers and uploads evidence on relevant changes.

Timing is informational on hosted runners: use identical hardware and repeated baseline/candidate runs before making a speed claim. A bounded computed window does not prove actual GUI frame latency, startup time, memory use, or remote transfer performance.

Report baseline and candidate measurements side by side. Do not claim a speedup without measured evidence. Investigate regressions instead of increasing timeouts or skipping tests to hide them.

## 3. Additional native platforms

The [cross-platform roadmap](CROSS-PLATFORM-ROADMAP.md) defines the current gaps. Build in reviewable layers: portable graph; platform-specific credential storage and PTY; native shell/tray/clipboard; sidecars; packaging; signed install/upgrade/launch; and user documentation. Validate Linux and macOS on their own runners and native machines before any supported desktop claim. Do not publish placeholders or call Windows-only functionality portable.

## 4. Before merging

```bash
npm run check:docs
node --test scripts/check-doc-links.test.mjs scripts/update-channel-handler.test.mjs
npm run test:frontend
npm run lint
```

Full CI remains required, especially for Rust or release-sensitive code. See [Contributing](../CONTRIBUTING.md). Open Issues should reflect real unfinished work; close them only with reproduced evidence and a reviewable fix.
