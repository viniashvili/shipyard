/** Shipyard mark: a pixel-art ship on a 12x12 grid. Sizes snap to whole-pixel cells (12, 24, 36...). */
const GRID = 12;
// [x, y, width, fill]: one-cell-tall runs of square pixels.
const RUNS: [number, number, number, string][] = [
  [5, 0, 1, 'hull'], [6, 0, 1, 'c'],
  [4, 1, 1, 'a'], [5, 1, 1, 'hull'], [6, 1, 1, 'b'],
  [3, 2, 2, 'a'], [5, 2, 1, 'hull'], [6, 2, 2, 'b'],
  [2, 3, 3, 'a'], [5, 3, 1, 'hull'], [6, 3, 3, 'b'],
  [1, 4, 4, 'a'], [5, 4, 1, 'hull'], [6, 4, 4, 'b'],
  [0, 5, 5, 'a'], [5, 5, 1, 'hull'], [6, 5, 5, 'b'],
  [5, 6, 1, 'hull'], [5, 7, 1, 'hull'],
  [0, 8, 12, 'hull'], [1, 9, 10, 'hull'], [2, 10, 8, 'hull'],
];

export function Logo({ size = 24 }: { size?: number }) {
  const px = Math.max(1, Math.round(size / GRID)) * GRID;
  return (
    <svg className="logo" width={px} height={px} viewBox={`0 0 ${GRID} ${GRID}`} shapeRendering="crispEdges" aria-hidden>
      {RUNS.map(([x, y, w, c]) => (
        <rect key={`${x}-${y}`} x={x} y={y} width={w} height={1} fill={`var(--logo-${c})`} />
      ))}
    </svg>
  );
}
