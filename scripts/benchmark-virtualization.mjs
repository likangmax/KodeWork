// Deterministic microbenchmark of the pure virtual-window calculation.
// No remote infrastructure, GUI, personal paths, or credentials are involved.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { cpus, platform, release, arch } from 'node:os'
import { dirname } from 'node:path'
import { performance } from 'node:perf_hooks'
import { pathToFileURL } from 'node:url'
import { calculateVirtualWindow } from '../src/files/virtualization.ts'

export function percentile(values, fraction) {
  assert(values.length > 0 && fraction > 0 && fraction <= 1)
  const sorted = [...values].sort((a, b) => a - b)
  return sorted[Math.ceil(sorted.length * fraction) - 1]
}

export function deterministicPositions(count, totalHeight, seed = 0x4b4f4445) {
  assert(Number.isSafeInteger(count) && count >= 1)
  assert(Number.isFinite(totalHeight) && totalHeight >= 0)
  let state = seed >>> 0
  return Array.from({ length: count }, () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0
    return (state / 0x100000000) * totalHeight
  })
}

export function runVirtualizationBenchmark({ samples = 15, iterations = 20_000 } = {}) {
  assert(Number.isSafeInteger(samples) && samples >= 1 && samples <= 100)
  assert(Number.isSafeInteger(iterations) && iterations >= 1 && iterations <= 100_000)
  const rowHeight = 34, viewportHeight = 680, overscan = 10
  const maxWindow = Math.ceil(viewportHeight / rowHeight) + 1 + 2 * overscan
  const scenarios = []
  for (const itemCount of [1_000, 10_000, 100_000, 1_000_000]) {
    const totalHeight = itemCount * rowHeight
    const positions = deterministicPositions(iterations, totalHeight)
    let observedMaxWindow = 0
    let checksum = 0
    // Validate each input outside the timing loop. A fast but incorrect window
    // cannot pass this gate.
    for (const pos of positions) {
      const window = calculateVirtualWindow(itemCount, pos, viewportHeight, rowHeight, overscan)
      const bounded = Math.min(Math.max(0, pos), Math.max(0, totalHeight - viewportHeight))
      assert(window.start >= 0 && window.end <= itemCount && window.end > window.start)
      assert(window.offsetTop === window.start * rowHeight)
      assert(window.totalHeight === totalHeight)
      assert(window.start * rowHeight <= bounded)
      assert(window.end * rowHeight >= Math.min(totalHeight, bounded + viewportHeight))
      assert(window.end - window.start <= maxWindow)
      observedMaxWindow = Math.max(observedMaxWindow, window.end - window.start)
    }
    function sample() {
      const begin = performance.now()
      let local = 0
      for (const pos of positions) {
        const window = calculateVirtualWindow(itemCount, pos, viewportHeight, rowHeight, overscan)
        local += window.start + window.end
      }
      const elapsed = performance.now() - begin
      checksum += local
      return elapsed * 1_000_000 / iterations
    }
    sample()
    sample()
    const nsPerCall = Array.from({ length: samples }, sample)
    scenarios.push({
      itemCount, observedMaxWindow, maxWindow, checksum,
      nsPerCall, p50Ns: percentile(nsPerCall, 0.50), p95Ns: percentile(nsPerCall, 0.95),
    })
  }
  return { schemaVersion: 1, samples, iterations, rowHeight, viewportHeight, overscan, scenarios }
}

function main() {
  const commit = execFileSync('git', ['rev-parse', 'HEAD'], { encoding: 'utf8' }).trim()
  const dirty = execFileSync('git', ['status', '--porcelain', '--untracked-files=no'], { encoding: 'utf8' }).trim() !== ''
  const result = {
    ...runVirtualizationBenchmark(),
    commit, dirty,
    environment: { node: process.version, platform: platform(), arch: arch(), release: release(), cpu: cpus()[0]?.model ?? 'unknown', logicalCpus: cpus().length },
    scope: 'pure virtual-window calculation only; not GUI latency, startup, memory, or SFTP throughput',
  }
  const output = process.argv[2] ?? 'test-results/benchmarks/virtualization.json'
  mkdirSync(dirname(output), { recursive: true })
  writeFileSync(output, JSON.stringify(result, null, 2) + '\n')
  console.log(JSON.stringify(result, null, 2))
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main()
