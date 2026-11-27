import React from "react";

interface MarkProps {
  size?: number;
  className?: string;
}

/**
 * The Typist mark: speech (three level bars) resolving into a text caret.
 * The tile takes the colourway's accent; the glyph is always white.
 */
export const Mark: React.FC<MarkProps> = ({ size = 28, className }) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 48 48"
    aria-hidden="true"
    className={className}
    xmlns="http://www.w3.org/2000/svg"
  >
    <rect width="48" height="48" rx="13" fill="var(--accent)" />
    <g fill="#fff">
      <rect x="9" y="19" width="4" height="10" rx="2" opacity="0.55" />
      <rect x="16.5" y="13" width="4" height="22" rx="2" opacity="0.55" />
      <rect x="24" y="17" width="4" height="14" rx="2" opacity="0.55" />
      <rect x="33.25" y="10" width="3.5" height="28" rx="1" />
      <rect x="30" y="9" width="10" height="3.5" rx="1.75" />
      <rect x="30" y="35.5" width="10" height="3.5" rx="1.75" />
    </g>
  </svg>
);

export default Mark;
