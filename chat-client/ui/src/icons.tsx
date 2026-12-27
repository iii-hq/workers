/**
 * The one icon the console's set does not have. It is drawn here and not added there: the set comes from the running
 * ADE, and a page that asks an older one for a new icon does not open at all.
 */
export function Smile({ size = 16 }: { size?: number }) {
  return (
    <svg
      aria-hidden
      fill="currentColor"
      height={size}
      viewBox="0 0 24 24"
      width={size}
      xmlns="http://www.w3.org/2000/svg"
    >
      <path
        clipRule="evenodd"
        d="M12 2C6.477 2 2 6.477 2 12C2 17.523 6.477 22 12 22C17.523 22 22 17.523 22 12C22 6.477 17.523 2 12 2ZM8.75 7.9C7.977 7.9 7.35 8.527 7.35 9.3C7.35 10.073 7.977 10.7 8.75 10.7C9.523 10.7 10.15 10.073 10.15 9.3C10.15 8.527 9.523 7.9 8.75 7.9ZM15.25 7.9C14.477 7.9 13.85 8.527 13.85 9.3C13.85 10.073 14.477 10.7 15.25 10.7C16.023 10.7 16.65 10.073 16.65 9.3C16.65 8.527 16.023 7.9 15.25 7.9ZM7.65 13.1C7.009 13.1 6.562 13.735 6.783 14.336C7.561 16.452 9.603 17.9 12 17.9C14.397 17.9 16.439 16.452 17.217 14.336C17.438 13.735 16.991 13.1 16.35 13.1H7.65Z"
        fillRule="evenodd"
      />
    </svg>
  )
}
