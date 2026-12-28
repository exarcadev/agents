const PATHS = {
  gear: (
    <>
      <circle cx="12" cy="12" r="2.7" />
      <path d="M10.3 5.5L10.7 3.1L13.3 3.1L13.7 5.5L15.4 6.2L17.3 4.8L19.2 6.7L17.8 8.6L18.5 10.3L20.9 10.7L20.9 13.3L18.5 13.7L17.8 15.4L19.2 17.3L17.3 19.2L15.4 17.8L13.7 18.5L13.3 20.9L10.7 20.9L10.3 18.5L8.6 17.8L6.7 19.2L4.8 17.3L6.2 15.4L5.5 13.7L3.1 13.3L3.1 10.7L5.5 10.3L6.2 8.6L4.8 6.7L6.7 4.8L8.6 6.2z" />
    </>
  ),
  sidebar: (
    <>
      <rect x="3.5" y="5" width="17" height="14" rx="3" />
      <path d="M9.5 5v14" />
    </>
  ),
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6.5" />
      <path d="M15.5 15.5L20.5 20.5" />
    </>
  ),
};

/** The line icons in the top bar. */
export function Icon({ name }: { name: keyof typeof PATHS }) {
  return (
    <svg className="line-icon ex-icon" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {PATHS[name]}
    </svg>
  );
}
