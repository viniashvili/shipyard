/** Shipyard mark: the crew's three blocks as cargo on a hull. Same drawing as the app icon, minus the crane. */
export function Logo({ size = 20 }: { size?: number }) {
  return (
    <svg className="logo" width={size} height={size} viewBox="0 0 64 64" shapeRendering="crispEdges" aria-hidden>
      <rect x="22" y="8" width="20" height="16" rx="1" fill="#ff8a24" />
      <rect x="10" y="26" width="20" height="16" rx="1" fill="#4fd1e8" />
      <rect x="34" y="26" width="20" height="16" rx="1" fill="#45d27c" />
      <path d="M4 44 H60 L54 57 H10 Z" fill="#e6edf7" />
      {size >= 40 && <path d="M8 61 H56" stroke="#ff8a24" strokeWidth="2" />}
    </svg>
  );
}
