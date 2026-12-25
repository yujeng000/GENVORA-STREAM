import type { ReactNode } from 'react';

/**
 * Ikon SVG inline milik proyek (v0.9). Tanpa library ikon dan tanpa aset
 * eksternal, sehingga aman terhadap CSP SPA. Semua ikon dekoratif: label
 * teks atau aria-label kontrolnya yang memberi nama, jadi ikon disembunyikan
 * dari teknologi bantu.
 */
export type IconName =
  | 'home'
  | 'stream'
  | 'upload'
  | 'library'
  | 'subtitles'
  | 'queue'
  | 'providers'
  | 'settings'
  | 'search'
  | 'link'
  | 'transcribe'
  | 'translate'
  | 'play'
  | 'check'
  | 'alert'
  | 'close'
  | 'arrow'
  | 'film'
  | 'download'
  | 'spark'
  | 'bolt'
  | 'history'
  | 'server'
  | 'folder'
  | 'cloud'
  | 'logout'
  | 'collapse'
  | 'expand'
  | 'scissors';

const PATHS: Record<IconName, ReactNode> = {
  home: (
    <>
      <path d="M4 11.5 12 4l8 7.5" />
      <path d="M6.5 10v9h11v-9" />
      <path d="M10 19v-5h4v5" />
    </>
  ),
  stream: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="3" />
      <path d="m10.5 9.5 4.5 2.5-4.5 2.5z" fill="currentColor" stroke="none" />
    </>
  ),
  upload: (
    <>
      <path d="M12 16V5" />
      <path d="m7 9.5 5-5 5 5" />
      <path d="M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2" />
    </>
  ),
  library: (
    <>
      <path d="M4 5.5A1.5 1.5 0 0 1 5.5 4H20v13H5.5A1.5 1.5 0 0 0 4 18.5z" />
      <path d="M4 18.5A1.5 1.5 0 0 1 5.5 17H20v3H5.5A1.5 1.5 0 0 1 4 18.5z" />
      <path d="m10 8 4 2.5-4 2.5z" fill="currentColor" stroke="none" />
    </>
  ),
  subtitles: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="3" />
      <path d="M6.5 14.5h4M13 14.5h4.5M6.5 11h7" />
    </>
  ),
  queue: (
    <>
      <path d="M8 6h12M8 12h12M8 18h12" />
      <path d="M4 6h.01M4 12h.01M4 18h.01" strokeWidth="2.6" />
    </>
  ),
  providers: (
    <>
      <rect x="7" y="7" width="10" height="10" rx="2" />
      <rect x="10.5" y="10.5" width="3" height="3" rx="0.8" />
      <path d="M9 7V4M12 7V4M15 7V4M9 20v-3M12 20v-3M15 20v-3M7 9H4M7 12H4M7 15H4M20 9h-3M20 12h-3M20 15h-3" />
    </>
  ),
  settings: (
    <>
      <circle cx="12" cy="12" r="3.2" />
      <path d="M12 3v2.4M12 18.6V21M3 12h2.4M18.6 12H21M5.6 5.6l1.7 1.7M16.7 16.7l1.7 1.7M18.4 5.6l-1.7 1.7M7.3 16.7l-1.7 1.7" />
    </>
  ),
  search: (
    <>
      <circle cx="11" cy="11" r="6.5" />
      <path d="m16 16 4.5 4.5" />
    </>
  ),
  link: (
    <>
      <path d="M10 14a4.5 4.5 0 0 0 6.4 0l3-3a4.5 4.5 0 0 0-6.4-6.4l-1.5 1.5" />
      <path d="M14 10a4.5 4.5 0 0 0-6.4 0l-3 3a4.5 4.5 0 0 0 6.4 6.4l1.5-1.5" />
    </>
  ),
  transcribe: <path d="M4 10v4M8 7v10M12 4.5v15M16 8v8M20 10.5v3" strokeWidth="2" />,
  translate: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M3.5 12h17M12 3.5c2.4 2.4 3.6 5.3 3.6 8.5s-1.2 6.1-3.6 8.5c-2.4-2.4-3.6-5.3-3.6-8.5s1.2-6.1 3.6-8.5z" />
    </>
  ),
  play: <path d="M8 5.5v13l11-6.5z" fill="currentColor" stroke="none" />,
  check: <path d="m4.5 12.5 5 5L19.5 7" strokeWidth="2.2" />,
  alert: (
    <>
      <path d="M12 4 2.8 20h18.4z" />
      <path d="M12 10v4.5M12 17.3h.01" strokeWidth="2.2" />
    </>
  ),
  close: <path d="m6 6 12 12M18 6 6 18" strokeWidth="2.2" />,
  arrow: <path d="M4.5 12h14M14 6.5l5.5 5.5-5.5 5.5" />,
  film: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2.5" />
      <path d="M7.5 4.5v15M16.5 4.5v15M3.5 9h4M3.5 15h4M16.5 9h4M16.5 15h4" />
    </>
  ),
  download: (
    <>
      <path d="M12 4v11" />
      <path d="m7 11 5 5 5-5" />
      <path d="M4 20h16" />
    </>
  ),
  spark: (
    <>
      <path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z" />
      <path d="M18.5 15.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z" />
    </>
  ),
  bolt: <path d="M13 2.5 5 13.5h5.5L9.5 21.5 19 10h-5.8z" fill="currentColor" stroke="none" />,
  history: (
    <>
      <path d="M3.5 12a8.5 8.5 0 1 1 2.5 6" />
      <path d="M3.5 7v5h5M12 8v4.5l3 2" />
    </>
  ),
  server: (
    <>
      <rect x="4" y="4" width="16" height="7" rx="2" />
      <rect x="4" y="13" width="16" height="7" rx="2" />
      <path d="M7.5 7.5h.01M7.5 16.5h.01" strokeWidth="2.6" />
    </>
  ),
  folder: (
    <>
      <path d="M3.5 7a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" />
    </>
  ),
  cloud: (
    <>
      <path d="M7 18.5h10.5a4 4 0 0 0 .6-7.95A6 6 0 0 0 6.4 8.6 4.8 4.8 0 0 0 7 18.5z" />
      <path d="M12 17v-6M9.5 13.5 12 11l2.5 2.5" />
    </>
  ),
  logout: (
    <>
      <path d="M14 4h3a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-3" />
      <path d="M4 12h11M11.5 7.5 16 12l-4.5 4.5" />
    </>
  ),
  collapse: <path d="m14.5 5-7 7 7 7M20 5l-7 7 7 7" />,
  expand: <path d="m9.5 5 7 7-7 7M4 5l7 7-7 7" />,
  scissors: (
    <>
      <circle cx="6" cy="6" r="2.5" />
      <circle cx="6" cy="18" r="2.5" />
      <path d="m8.2 7.8 11.3 10.2M8.2 16.2 19.5 6" />
    </>
  ),
};

export function Icon({ name, className }: { name: IconName; className?: string }) {
  return (
    <svg className={className ? `icon ${className}` : 'icon'} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
      {PATHS[name]}
    </svg>
  );
}
