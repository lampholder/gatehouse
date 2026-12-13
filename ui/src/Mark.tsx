// The gatehouse mark (docs/design/icon): the brand, always with the door
// open. The tile's colour comes from CSS (.gh-mark). One outline with the
// door as a notch: drawn as a cut-out, the door's bottom edge met the
// wall's and left a hairline across the doorway at small sizes.
export function Mark({ size }: { size: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 18 18" aria-hidden="true" focusable="false">
      <path
        fill="currentColor"
        d="M2 16.5V3h2.5v3h3.25V3h2.5v3h3.25V3H16v13.5h-4.5V11a2.5 2.5 0 0 0-5 0v5.5Z"
      />
    </svg>
  );
}
