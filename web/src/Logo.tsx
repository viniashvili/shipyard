/** Shipyard mark: the crew's three blocks as cargo on a hull. Same drawing as the app icon, minus the crane. */
export function Logo({ size = 20 }: { size?: number }) {
  return (
    <svg className="logo" width={size} height={size} viewBox="0 0 64 64" aria-hidden>
      <rect x="22" y="8" width="20" height="15" rx="3.5" fill="#f5b740" />
      <rect x="10.5" y="25" width="20" height="15" rx="3.5" fill="#5ea3ff" />
      <rect x="33.5" y="25" width="20" height="15" rx="3.5" fill="#45d27c" />
      <path d="M4 43 H60 L54.5 56 Q53.6 58 51.5 58 H12.5 Q10.4 58 9.5 56 Z" fill="#e9eef8" />
    </svg>
  );
}
