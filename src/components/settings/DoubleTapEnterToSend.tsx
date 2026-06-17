import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

interface DoubleTapEnterToSendProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

export const DoubleTapEnterToSend: React.FC<DoubleTapEnterToSendProps> =
  React.memo(({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const enabled = getSetting("double_tap_enter_to_send") ?? true;

    return (
      <ToggleSwitch
        checked={enabled}
        onChange={(value) => updateSetting("double_tap_enter_to_send", value)}
        isUpdating={isUpdating("double_tap_enter_to_send")}
        label={t("settings.general.doubleTapEnterToSend.label")}
        description={t("settings.general.doubleTapEnterToSend.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    );
  });
