// VMD time stays in 30 fps units. Use integer half-frame ticks for both
// display and physics. Round to nearest tick to absorb RAF timestamp jitter.
export function playbackStamp(
  elapsedMs: number,
  initial: number,
  end: number,
  speed: number,
  cycle: boolean,
) {
  const period = (cycle ? end : end + 1) * 2;
  const ticks = Math.round(initial * 2) + Math.round(Math.max(0, elapsedMs) * 0.06 * speed);
  return { frame: Math.min(end, (ticks % period) / 2), lap: Math.floor(ticks / period) };
}
