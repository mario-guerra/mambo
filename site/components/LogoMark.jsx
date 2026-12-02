// Folded-ribbon Photolith Amber "M" — geometry from
// docs/_branding/assets/mambo-logo-mark.svg (do not alter facets/gradients).
// `flat` renders solid-fill facets (nav size); default renders full gradients.
export default function LogoMark({ width = 30, height = 28, className, idPrefix = 'm' }) {
  return (
    <svg
      width={width}
      height={height}
      viewBox="0 0 212 196"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`${idPrefix}-hi`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#FFC224" />
          <stop offset="100%" stopColor="#F59E0B" />
        </linearGradient>
        <linearGradient id={`${idPrefix}-mid`} x1="0%" y1="0%" x2="0%" y2="100%">
          <stop offset="0%" stopColor="#F59E0B" />
          <stop offset="100%" stopColor="#D97706" />
        </linearGradient>
        <linearGradient id={`${idPrefix}-lo`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#D97706" />
          <stop offset="100%" stopColor="#B45309" />
        </linearGradient>
        <linearGradient id={`${idPrefix}-wl`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#F59E0B" />
          <stop offset="100%" stopColor="#C96A04" />
        </linearGradient>
        <linearGradient id={`${idPrefix}-wr`} x1="100%" y1="0%" x2="0%" y2="100%">
          <stop offset="0%" stopColor="#E68A00" />
          <stop offset="100%" stopColor="#B85D00" />
        </linearGradient>
      </defs>
      <g transform="translate(0,-2) scale(1.06,0.96)">
        <polygon points="16,34 46,16 46,190 16,174" fill={`url(#${idPrefix}-wl)`} />
        <polygon points="184,34 154,16 154,190 184,174" fill={`url(#${idPrefix}-wr)`} />
        <polygon points="46,16 100,76 100,112 46,52" fill={`url(#${idPrefix}-hi)`} />
        <polygon points="154,16 100,76 100,112 154,52" fill={`url(#${idPrefix}-mid)`} />
        <line x1="100" y1="76" x2="100" y2="112" stroke="#B45309" strokeWidth="1.2" opacity="0.45" />
        <polygon points="46,153.7 62,136 78.4,154.2 46,190" fill={`url(#${idPrefix}-lo)`} />
        <polygon points="154,153.7 138,136 121.6,154.2 154,190" fill={`url(#${idPrefix}-lo)`} />
        <polygon points="62,88 100,130 100,178 62,136" fill={`url(#${idPrefix}-hi)`} />
        <polygon points="138,88 100,130 100,178 138,136" fill={`url(#${idPrefix}-mid)`} />
        <line x1="100" y1="130" x2="100" y2="178" stroke="#B45309" strokeWidth="1.2" opacity="0.45" />
      </g>
    </svg>
  );
}
