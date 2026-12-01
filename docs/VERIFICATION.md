# Verification report — 2026-10-13 audit and remediation

This document records what was verified about this repository, how each claim was
produced, and what is deliberately **not** verified. It exists so that a reviewer
can re-run the evidence instead of trusting a summary.

**Levels of evidence are not interchangeable.** "Tests pass" is not "a release was
built", which is not "an installed copy upgrades", which is not "the production
update channel works". Each section below says which level it reaches.

**Nothing in this report is delivered to users yet.** The newest published release
is `v0.2.3`; everything described here sits on `main` ahead of it. Passing gates on
`main` is not a release.

Baseline: `3129c01` (the merge of PR #85). Work under review: the commits after it
up to the one that introduced this file, plus the follow-up pull requests listed in
§11.

## 0. Corrections from external review

An independent review of the first version of this report found real gaps in it.
They are recorded here rather than quietly fixed, because the pattern matters:

| Claim in the first version | What was actually true |
| --- | --- |
| "the interactive budget covers every interactive-capable site (connect_stream x2, authenticate x2)" | The **proxy** branch still used `connect_timeout`, so Tailscale-style proxy connections had a ~15 s window for a 60 s approval. Fixed; now covered by a behavioural test that measures the deadline (§7). |
| "all undeliverable keyboard-interactive answers are wiped" | Three broker-side paths were wiped, but an answer **rejected for a wrong count** after delivery, and one rejected by the Tauri IPC size check, were dropped unwiped. Both now hold the answers in a `Zeroizing` owner until they are handed to the SSH layer, so every early return wipes (§7). |
| "the shipped-graph check proves the advisory crate is not shipped" | A `cargo tree` invocation that **failed** was read as "crate absent", so the check could pass without inspecting anything. It now fails closed, with a self-test for the classifier (§4). |
| "the panic scan covers production sources" | It truncated each file at the first `#[cfg(test)]`, so production code after a test module was never scanned, and it reported line numbers from the stripped text. Now it removes only `#[cfg(test)]` items and reports real line numbers (§7). |
| "`use-effect-cleanup.test.ts` guards effect cleanup" | It is a structural text check, not a behavioural one: it cannot prove that a cleanup runs or runs in the right order (§7). |

The general lesson, stated once: a guard that reports success when its own
inspection fails is worse than no guard, because it is trusted.

## 1. Automated gates

The CI configuration now defines seven jobs (one uses a two-platform matrix); the
`rust` context aggregates Windows Rust, dependency and secret policy, Desktop build,
and Real SSH server. Historical test results below remain those of the October audit.

| Job | What it proves |
| --- | --- |
| `frontend` | locked install, oxlint (0 warnings), local documentation links, catalogue/version checks, vitest, `node --test` for the release scripts, production build |
| `windows-rust` | sidecar preparation, `cargo fmt --check`, locked clippy with `-D warnings`, full locked workspace tests, two native PowerShell ConPTY readiness repeats |
| `desktop-build` | `tauri build --no-bundle` in the release profile — the Tauri CLI version preflight, codegen, frontend build and release link that no other context exercises |
| `dependency-security` | production `npm audit`, `cargo audit` (RustSec), tracked-secret patterns, and the shipped-graph proof described in §4 |
| `portable-rust` (Linux, macOS) | the core crates build and test off Windows |
| `real-ssh` | real OpenSSH server integration (see §7a) |
| `rust` | aggregate gate for Windows Rust, dependency/security, desktop build and real SSH |

Local equivalents for the frontend and workspace checks, on a clean checkout (not a substitute for the desktop build, real SSH job, or install acceptance workflow):

```
npm ci && npm run lint && npm run check:docs && npm run check:versions \
  && npm run check:shipped-graph && npm run test:frontend && npm run build
node --test scripts/verify-updater-signature.test.mjs
node --test scripts/check-tauri-versions.test.mjs
node --test scripts/check-doc-links.test.mjs
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
```

Last observed result at the time of writing: **224 Rust tests passed, 0 failed**
(47 test binaries), 52 frontend tests, fmt and clippy clean, all script suites
green, seven-job CI success. The `Real SSH server` job and the separate `Install acceptance` workflow are described in §7a and §7b.

## 2. Long-run reliability

`scripts/run-soak-matrix.ps1 -Hours 1 -IncludeLargeTransfer`, with its own
`CARGO_TARGET_DIR`, on a frozen tree:

- **1364 of 1364 gates passed, 0 failures, 3631 s (60.5 min)**;
- includes 20 concurrent PTY panes, network drop/reconnect state tests, the
  25-test transfer pause/resume/retry/cancel matrix, and a 512 MiB streaming
  transfer;
- the stability loop completed 680 SSH iterations plus 680 SFTP iterations.

The script itself had to be fixed first: a script-wide
`ErrorActionPreference = 'Stop'` turns cargo's stderr progress output into a
terminating error under Windows PowerShell 5.1, so it had only ever run under
pwsh 7, and its stability loop checked one exit code for two commands.

## 3. Reproducibility of the committed state

A pristine `git clone` of the pushed commit, with a cold target directory,
`npm ci`, and no other preparation:

- all 11 frontend and Rust gates pass, `FAILED STEPS: 0`;
- repeated for two different commits during the session with the same result.

## 4. Dependency and shipped-artifact claims

- `cargo tree --target x86_64-pc-windows-msvc` contains **no** `glib`, `gtk`,
  `atk`, `gdk`, `webkit2gtk` or `libappindicator`; the same crates are present in
  the Linux graph. `scripts/check-shipped-graph.mjs` enforces both directions
  (absence in the shipped graph, presence in the unshipped one, so a broken cargo
  invocation cannot make the check vacuous) and runs in CI. Mutation check:
  adding `tauri` — a crate that *is* in the shipped graph — makes it fail.
- `tauri-plugin-updater` is pinned to `>= 2.13`, the first line that implements
  `requireSignedVersion`. With the previous `"2.10.1"` requirement,
  `cargo update -p tauri-plugin-updater --precise 2.11.0` was accepted and would
  have shipped a build where the flag is present but inert; it is now rejected.
- Every workspace member builds in isolation (`cargo check -p <crate>`); two
  crates previously failed because they used `tokio::process` without declaring
  the `process` feature and only compiled through feature unification.

## 5. Update channel

`scripts/verify-release.ps1` fetches a published `latest.json`, downloads the
artifact it points at, and verifies the minisign signature **and** the version
bound into the signed trusted comment. The channel as a whole is rehearsed by
publishing a real signed MSI into a local tree, serving it over TLS, and then
verifying it — plus the three ways a channel can lie. Last result, over
`https://127.0.0.1` with a locally trusted CA and no skipped certificate check:

```
PASS  publish: signed artifact lands in the channel
PASS  serve: manifest is reachable over TLS
PASS  verify: manifest + artifact verify end to end   (version + SHA-256)
PASS  negative: a rollback is detected                (expected-version mismatch)
PASS  negative: a re-labelled manifest is refused     (signed version still old)
PASS  negative: a tampered artifact is refused        (minisign fails)
PASS  verify: restored artifact verifies again
PASS  config restored byte for byte
```

Direct evidence for the version binding, with the matching key: announcing 0.2.5
or 0.2.3 for a 0.2.4-signed artifact exits 1 with `Authenticated signed updater
version does not match the announced version`; announcing 0.2.4 exits 0.

The client enforces the same property: `tauri-plugin-updater` 2.13.1
(`updater.rs`, `verify_signature`) verifies the artifact first and only then reads
the signature's trusted comment to compare the signed version with the announced
one, failing closed with `MissingSignedVersion` when the signature carries none
and `requireSignedVersion` is set.

The manifest carries the artifact under **both** `windows-x86_64-msi` and
`windows-x86_64`, because the plugin searches `{os}-{arch}-{installer}` first and
falls back to `{os}-{arch}`; publishing both spellings removes the dependency on
the fallback, and the generator refuses a manifest whose two keys disagree.

## 6. Installed-client migration

Whether an installed copy migrates is a property of the MSI database, and it was
checked against the copy actually installed on the test machine (Kodework Windows
0.2.2, ProductCode `{E091E48C-A611-48D7-8676-7E4FDF858B4E}`) **without installing
or uninstalling anything**, by reading the Windows Installer databases:

- UpgradeCode matches the installed product, so the package is treated as an
  upgrade rather than a parallel product;
- ProductCode differs, so it is a major upgrade rather than a re-install;
- ProductVersion is greater (0.2.2 → 0.2.4) and the `Upgrade` table covers the
  installed version (`attrs=257`, action `WIX_UPGRADE_DETECTED`);
- `RemoveExistingProducts` is scheduled in `InstallExecuteSequence`
  (sequence 1501) — WiX's `MajorUpgrade` removes the previous version through
  that action, not through the `Upgrade` table's `Remove` column;
- `ALLUSERS=1`, matching the installed scope.

## 7. Behavioural fixes with mutation-checked tests

Each of these shipped with a test, and the test was shown to fail when the fix is
reverted (mutation), so the suite bites rather than merely passing:

| Fix | Mutation that must fail the test |
| --- | --- |
| `shell_quote` quoting rule | remove the single-quote escaping → `sh` reports `unexpected EOF while looking for matching '` |
| interactive prompt budget | use the transport timeout for authentication again → the budget test reports the transport timing |
| updater verifier invoked through a path alias | restore the naive `import.meta.url` comparison → the alias regression test fails |
| keyboard-interactive answers that cannot be delivered | delete either wipe → "an answer whose prompt is gone must be wiped" / "an answer with no waiting prompt must be wiped" |
| renderer effect cleanup | delete a `cancelAnimationFrame` → "registers requestAnimationFrame without a matching dispose" |
| shipped dependency graph | add a crate that is in the shipped graph → "FAIL tauri is in the x86_64-pc-windows-msvc graph" |
| shipped-graph classifier | make a failed inspection read as 'absent' → two classifier tests fail |
| proxy key-exchange budget | revert only the proxy branch to the transport timeout → "proxy key exchange was cut short by the transport timeout: 676.4434ms" |
| panic scan coverage | plant `unreachable!` after a test module → the scan fails and reports the real line number (invisible before) |

Other invariants added in the same style: dead i18n catalogue keys and catalogue
parity, `danger_policy` (whitespace/case evasion, composition never Safe, the
observational set stays Safe), and a source scan for `unreachable!`/`todo!`/
`unimplemented!` in production sources (the library crates also carry
`#![cfg_attr(not(test), deny(clippy::unreachable))]`; `src-tauri` cannot, because
`#[tauri::command]` expands to `unreachable!()`).

## 7a. Real SSH server

Everything above that exercises SSH uses the in-process fake server in
`kodework-testkit`, which shares this workspace's crate versions and never leaves
the process. The `Real SSH server` CI job starts an actual OpenSSH `sshd` on the
runner and points `crates/kodework-ssh/tests/real_server.rs` at it:

- a command round trip, including the exit status the server reports;
- an SFTP cycle (create, write, read back byte for byte, list, delete) inside a
  directory created for that run and removed by it, so the tests are safe to point
  at a server someone cares about;
- a PTY that is resized and then asked to report its size, asserting both the
  shell's output and the resized dimensions from the event stream.

The job proves the key authenticates with the OpenSSH client before the Rust tests
run, so an sshd-side problem reports the server log instead of looking like a
client failure. It is part of the required aggregate `rust` context: it ran green on
every CI run while it was advisory, and it runs in parallel, so being required costs
no wall-clock time.

## 7b. Install acceptance on a disposable runner

Section 6 records what the MSI databases say; this records what a machine does.
`.github/workflows/install-acceptance.yml` runs
`scripts/verify-install-upgrade.ps1` on a disposable Windows runner: install the
previously published release, install the new package over it, assert the previous
ProductCode is gone rather than side by side, assert the version and the
executable, **start the installed application and wait for its window**, then
uninstall and assert the machine is clean.

Observed on the runner:

```
PASS  machine starts without a Kodework install            clean
PASS  previous release installs and registers              0.2.3 {B5E10E4F-...}
PASS  exactly one Kodework product is registered           0.2.4 {AB54C436-...}
PASS  the previous version was removed, not left side by side previous={B5E10E4F-...}
PASS  installed version matches the package                package=0.2.4 installed=0.2.4
PASS  the installed executable is present                  C:\Program Files\Kodework Windows\kodework-tauri.exe
PASS  the installed application starts                     window created
PASS  uninstall removes 0.2.4                              msiexec /x exit 0
PASS  no Kodework product remains
```

It is deliberately not run on the workstation used for the rest of this report,
which already has an installation: the script refuses to start there rather than
mutating it.

## 8. Native Windows observations

Measured on the release binary produced by `scripts/build-release.ps1`
counterparts, using `scripts/measure-startup.ps1`:

- window creation 144–740 ms (p50 158 ms), idle RSS ≈ 27 MB;
- the local PTY suite, including the real ConPTY round trip, passed 20 consecutive
  runs (1.52–3.22 s each).

## 9. Not verified

- **Public update endpoint** (`updates.kodework.dev`): no DNS, origin or bucket is
  provisioned. The channel format, transport (locally over TLS), signature and
  version binding are verified; the origin itself is an operational step.
- **Authenticode**: requires a commercial certificate; every rehearsal passes
  `-RequireAuthenticode:$false` deliberately.
- **Real remote hosts**: SSH against a real server is covered (§7a); what remains
  uncovered is a real Tailscale network, a real jump host, a third-party SFTP
  server and a real Linux host. The soak matrix and the fake-server tests share
  this workspace's crate versions, so they cannot stand in for those.
- **A real install/upgrade on a workstation**: not performed, because a Kodework
  installation already exists on the test machine and mutating it was out of
  scope. §7b is the equivalent evidence from a disposable runner.

## 10. What each guard actually guarantees

Recording the limits of the guards, because a guard that is trusted for more than
it proves is a liability:

- `scripts/check-shipped-graph.mjs` — proves that named crates are absent from the
  `x86_64-pc-windows-msvc` dependency graph and present in the Linux one, and now
  fails closed when an inspection cannot run. It is **not** a dependency audit of
  the built artifact: it inspects the resolved graph, not the linked binary or the
  bundled sidecars.
- `crates/kodework-domain/tests/panic_free_sources.rs` — a source-level convention
  check. It does not cover macro-generated code, third-party crates, or panics that
  are not one of the three named macros (allocation failure, arithmetic overflow in
  a build with overflow checks off). It now scans production code that follows a
  test module and reports real line numbers.
- `src/use-effect-cleanup.test.ts` — a structural check that an effect which
  registers something also disposes it. It cannot prove that a cleanup runs, or
  in what order relative to async work. Behavioural coverage would need a DOM test
  environment, which this project does not currently have.
- `src/i18n-usage.test.ts` — proves no catalogue key is unreferenced and that both
  catalogues carry the same keys. It cannot prove a string is *displayed* correctly.
- The keyboard-interactive wiping — the `Zeroizing` owner makes every early return
  wipe, which is enforced by the type system rather than observed by a test. The
  copy that `russh` takes ownership of cannot be wiped from this side, and keeping
  a second copy to wipe would leave strictly more plaintext in the process than it
  removes.

## 11. Process notes

- The first 17 commits were pushed **directly to `main`**, not through pull
  requests: `enforce_admins` was `false`, so an owner push bypassed the required
  checks. They were validated by CI on `main` afterwards, but there is no review
  trail. Everything after that went through pull requests (#86-#90) whose required
  checks had to pass first, and `enforce_admins` has since been enabled, so a
  direct push to `main` is refused rather than merely discouraged.
- Two independent reviews found real problems in this work and in this report, and
  both were acted on rather than argued with: the external review summarised in §0
  (four narrowed claims) and GitHub Copilot's review of the pull requests (four
  findings: the acceptance trigger omitted build inputs, `-SkipLaunchCheck`
  guaranteed a failed run, the SFTP test was destructive on a user-supplied server,
  and the PTY test did not assert what it was named for). Each finding was fixed,
  and the history records why each change was made.

- The harness scripts used for the one-off checks in §2, §3, §5 and §6 live outside
  the repository as development aids; the method and the exact commands are
  described above so they can be re-created. The ones meant to be re-run by
  maintainers are in the tree: `scripts/verify-release.ps1`,
  `scripts/serve-update-channel.mjs`, `scripts/publish-update.ps1`,
  `scripts/check-shipped-graph.mjs` and `scripts/verify-install-upgrade.ps1`.
