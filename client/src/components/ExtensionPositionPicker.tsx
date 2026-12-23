import { useId } from "react";
import { EXTENSION_POSITIONS, type ExtensionPosition } from "../lib/api";
import { useT } from "../lib/i18n";

export function ExtensionPositionPicker({ value = "right", disabled, onChange }: {
  value?: ExtensionPosition; disabled: boolean; onChange: (position: ExtensionPosition) => void;
}) {
  const t = useT();
  const id = useId();
  return (
    <div className="field extension-position">
      <span className="field-label" id={id}>{t("extension.position")}</span>
      <div className="choices" role="radiogroup" aria-labelledby={id}>
        {EXTENSION_POSITIONS.map((position) => (
          <label key={position} htmlFor={`${id}-${position}`} className={value === position ? "active" : undefined}>
            <input type="radio" name={id} id={`${id}-${position}`} value={position}
              disabled={disabled} checked={value === position} onChange={() => onChange(position)} />
            <span>{t(`extension.${position}`)}</span>
          </label>
        ))}
      </div>
    </div>
  );
}
