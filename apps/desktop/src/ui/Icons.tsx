// Inline SVG icons (no external assets; CSP-safe). Stroke icons inherit currentColor.
const base = { width: 20, height: 20, viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', strokeWidth: 1.8, strokeLinecap: 'round' as const, strokeLinejoin: 'round' as const, 'aria-hidden': true };

export function LogoMark({ size = 30 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 40 40" aria-hidden="true" className="logo-mark">
      <defs>
        <linearGradient id="lg-mohan" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stopColor="#22d3ee" /><stop offset=".55" stopColor="#818cf8" /><stop offset="1" stopColor="#f472b6" />
        </linearGradient>
      </defs>
      <path d="M20 2.5 35.2 11.2v17.6L20 37.5 4.8 28.8V11.2Z" fill="none" stroke="url(#lg-mohan)" strokeWidth="2.2" />
      {/* four rings meeting in one network */}
      <circle cx="20" cy="12.5" r="3" fill="#fb7185" /><circle cx="27.5" cy="20" r="3" fill="#2dd4bf" />
      <circle cx="20" cy="27.5" r="3" fill="#60a5fa" /><circle cx="12.5" cy="20" r="3" fill="#c084fc" />
      <path d="M20 15.5v9M15.5 20h9" stroke="url(#lg-mohan)" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  );
}

export const RingIcon = ({ code }: { code: string }) => {
  switch (code) {
    case 'Med': return <svg {...base}><path d="M3 12h4l2-5 4 10 2-5h6" /></svg>; // pulse
    case 'Mnt': return <svg {...base}><path d="M14.7 6.3a4 4 0 0 0-5.4 5.2L3.5 17.3a1.8 1.8 0 0 0 2.6 2.6l5.8-5.8a4 4 0 0 0 5.2-5.4l-2.6 2.6-2.4-.6-.6-2.4Z" /></svg>; // wrench
    case 'Adm': return <svg {...base}><rect x="3.5" y="3.5" width="7" height="7" rx="1.5" /><rect x="13.5" y="3.5" width="7" height="7" rx="1.5" /><rect x="3.5" y="13.5" width="7" height="7" rx="1.5" /><rect x="13.5" y="13.5" width="7" height="7" rx="1.5" /></svg>; // grid
    case 'Edu': return <svg {...base}><path d="m2.5 9 9.5-4.5L21.5 9 12 13.5Z" /><path d="M6.5 11v4.5c1.6 1.6 3.4 2.3 5.5 2.3s3.9-.7 5.5-2.3V11" /><path d="M21.5 9v5" /></svg>; // cap
    default: return null;
  }
};

export const HomeIcon = () => <svg {...base}><path d="m3.5 11 8.5-7 8.5 7" /><path d="M5.5 9.5V20h13V9.5" /></svg>;
export const SunIcon = () => <svg {...base}><circle cx="12" cy="12" r="4" /><path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4" /></svg>;
export const MoonIcon = () => <svg {...base}><path d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5Z" /></svg>;
export const LogoutIcon = () => <svg {...base}><path d="M15 4h3.5A1.5 1.5 0 0 1 20 5.5v13a1.5 1.5 0 0 1-1.5 1.5H15" /><path d="M10 16.5 14.5 12 10 7.5M14.5 12H4" /></svg>;
export const ChevronIcon = () => <svg {...base} width={16} height={16}><path d="m9 6 6 6-6 6" /></svg>;
