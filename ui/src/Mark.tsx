// The gatehouse mark (docs/design/icon): the brand, always with the door
// open. The tile's colour comes from CSS (.gh-mark).
export function Mark({ size }: { size: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 18 18" aria-hidden="true" focusable="false">
      <path
        fill="currentColor"
        fillRule="evenodd"
        d="M2 16.5V3h2.5v3h3.25V3h2.5v3h3.25V3H16v13.5ZM6.5 16.5V11a2.5 2.5 0 0 1 5 0v5.5Z"
      />
    </svg>
  );
}
