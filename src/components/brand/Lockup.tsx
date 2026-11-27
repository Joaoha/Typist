import React from "react";
import { useTranslation } from "react-i18next";
import { Mark } from "./Mark";

/** The product name is a brand, not a translatable string. */
export const PRODUCT_NAME = "Typist";

interface LockupProps {
  /**
   * Name of the Agent System deployment this edition is built for
   * ("Agent Purple", ...). Unbranded builds pass nothing and get no sub-line.
   */
  host?: string | null;
  /** Mark size in px; the wordmark scales with it. */
  size?: number;
  className?: string;
}

/** The mark beside the wordmark, with the edition sub-line when branded. */
export const Lockup: React.FC<LockupProps> = ({
  host,
  size = 28,
  className = "",
}) => {
  const { t } = useTranslation();
  const scale = size / 28;
  return (
    <div
      className={`flex items-center ${className}`}
      style={{ gap: 10 * scale }}
    >
      <Mark size={size} />
      <div className="min-w-0 leading-none text-start">
        <div
          className="ty-display leading-none"
          style={{ fontSize: 18 * scale }}
        >
          {PRODUCT_NAME}
        </div>
        {host && (
          <div
            data-testid="lockup-host"
            className="truncate text-muted leading-none"
            style={{ fontSize: 11 * scale, marginTop: 4 * scale }}
          >
            {t("brand.forHost", { name: host })}
          </div>
        )}
      </div>
    </div>
  );
};

export default Lockup;
