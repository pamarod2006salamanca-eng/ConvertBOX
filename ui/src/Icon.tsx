const PATHS = {
  convert: "M4 8.5h13.5M13.5 4.5l4 4-4 4M20 15.5H6.5M10.5 11.5l-4 4 4 4",
  edit: "M6.500 8.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5ZM6.500 20.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5ZM8.500 7.500 20 18M8.500 16.500 20 6",
  history: "M4 12a8 8 0 1 0 2.600-5.900M4 4v4h4M12 8v4.500l3 1.800",
  download: "M6.5 5h11A3.5 3.5 0 0 1 21 8.5v7a3.5 3.5 0 0 1-3.5 3.5h-11A3.5 3.5 0 0 1 3 15.5v-7A3.5 3.5 0 0 1 6.5 5ZM10 9l5 3-5 3Z",
  pdf: "M13.5 3H8a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3h8a3 3 0 0 0 3-3V8.5ZM13.5 3v5.5H19M9 13h6M9 16.5h4",
  ai: "M11 4c.9 4.7 2.3 6.100 7 7-4.700.9-6.100 2.300-7 7-.9-4.700-2.300-6.100-7-7 4.700-.9 6.100-2.300 7-7ZM18.500 15.500v5M16 18h5",
  engines: "M9 6h6a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3V9a3 3 0 0 1 3-3ZM10 10h4v4h-4ZM9.500 3v3M14.500 3v3M9.500 18v3M14.500 18v3M3 9.500h3M3 14.500h3M18 9.500h3M18 14.500h3",
  settings: "M4 7h8M18 7h2M4 17h2M12 17h8M15 4.500a2.500 2.500 0 1 1 0 5 2.500 2.500 0 0 1 0-5ZM9 14.500a2.500 2.500 0 1 1 0 5 2.500 2.500 0 0 1 0-5Z",
  trash: "M4.500 7h15M9.500 7V4.500h5V7M6.500 7l.8 11a2 2 0 0 0 2 1.900h5.400a2 2 0 0 0 2-1.900l.8-11M10.300 11v5M13.700 11v5",
};

export function Icon({ name }: { name: keyof typeof PATHS }) {
  return <svg className="icon" viewBox="0 0 24 24" aria-hidden="true"><path d={PATHS[name]} /></svg>;
}

/** El logo, simplificado para tamaños pequeños. */
export function Mark() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <defs>
        <linearGradient id="mark-in" x2="0" y2="1"><stop stopColor="#c6f135" /><stop offset="1" stopColor="#8fc412" /></linearGradient>
        <linearGradient id="mark-out" x2="0" y2="1"><stop stopColor="#2fe6de" /><stop offset="1" stopColor="#0ba3b0" /></linearGradient>
        <linearGradient id="mark-box" x2=".7" y2="1"><stop stopColor="#fff" stopOpacity=".62" /><stop offset="1" stopColor="#fff" stopOpacity=".2" /></linearGradient>
      </defs>
      <rect x="1" y="1" width="11.5" height="11.5" rx="3.2" fill="url(#mark-in)" />
      <circle cx="17" cy="17" r="6" fill="url(#mark-out)" />
      <rect x="5.75" y="5.75" width="12.5" height="12.5" rx="3.6" fill="#6b747c" fillOpacity=".5" />
      <rect x="5.75" y="5.75" width="12.5" height="12.5" rx="3.6" fill="url(#mark-box)" stroke="#fff" strokeOpacity=".9" strokeWidth="1.1" />
    </svg>
  );
}
