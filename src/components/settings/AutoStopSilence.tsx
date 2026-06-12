import React from "react";
import { useTranslation } from "react-i18next";
import { Slider } from "../ui/Slider";
import { useSettings } from "../../hooks/useSettings";

interface AutoStopSilenceProps {
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

/** Silence gap (seconds) before an auto-stop binding stops recording. */
export const AutoStopSilence: React.FC<AutoStopSilenceProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, updateSetting } = useSettings();

  return (
    <Slider
      value={settings?.auto_stop_silence_secs ?? 4}
      onChange={(value) => updateSetting("auto_stop_silence_secs", value)}
      min={1}
      max={15}
      step={0.5}
      label={t("settings.general.autoStopSilence.label")}
      description={t("settings.general.autoStopSilence.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      formatValue={(v) => `${v}s`}
    />
  );
};
