export type VirtualWindow = {
  start: number
  end: number
  offsetTop: number
  totalHeight: number
}

export const calculateVirtualWindow = (
  itemCount: number,
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  overscan: number,
): VirtualWindow => {
  if (itemCount <= 0 || rowHeight <= 0) {
    return { start: 0, end: 0, offsetTop: 0, totalHeight: 0 }
  }
  const safeViewport = Math.max(0, viewportHeight)
  const totalHeight = itemCount * rowHeight
  const maxScrollTop = Math.max(0, totalHeight - safeViewport)
  const boundedScrollTop = Math.min(Math.max(0, scrollTop), maxScrollTop)
  const firstVisible = Math.min(itemCount - 1, Math.floor(boundedScrollTop / rowHeight))
  // Use the viewport's actual bottom edge, not just its height: at a
  // fractional-row scroll offset, another partially visible row is needed.
  const lastExclusive = Math.max(firstVisible + 1, Math.ceil((boundedScrollTop + safeViewport) / rowHeight))
  const start = Math.max(0, firstVisible - Math.max(0, overscan))
  const end = Math.min(itemCount, lastExclusive + Math.max(0, overscan))
  return {
    start,
    end,
    offsetTop: start * rowHeight,
    totalHeight,
  }
}
