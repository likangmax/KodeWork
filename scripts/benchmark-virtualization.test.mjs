import test from 'node:test'
import assert from 'node:assert/strict'
import { deterministicPositions, percentile, runVirtualizationBenchmark } from './benchmark-virtualization.mjs'

test('nearest-rank percentile does not mutate input', () => {
  const input = [9, 1, 4, 2, 8]
  assert.equal(percentile(input, 0.50), 4)
  assert.equal(percentile(input, 0.95), 9)
  assert.deepEqual(input, [9, 1, 4, 2, 8])
})

test('workload is reproducible and bounded', () => {
  const a = deterministicPositions(100, 34000)
  assert.deepEqual(a, deterministicPositions(100, 34000))
  assert(a.every((value) => value >= 0 && value < 34000))
})

test('all four fixture sizes keep the visible range bounded', () => {
  const result = runVirtualizationBenchmark({ samples: 2, iterations: 1000 })
  assert.deepEqual(result.scenarios.map((scenario) => scenario.itemCount), [1000, 10000, 100000, 1000000])
  for (const scenario of result.scenarios) {
    assert(scenario.observedMaxWindow <= 41)
    assert.equal(scenario.nsPerCall.length, 2)
    assert(Number.isFinite(scenario.p95Ns))
    assert(scenario.checksum > 0)
  }
})
