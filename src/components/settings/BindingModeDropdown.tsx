import React from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../hooks/useSettings";
import type { RecordingMode } from "@/bindings";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";

interface BindingModeDropdownProps {
  bindingId: string;
  descriptionMode?: "tooltip" | "inline";
  grouped?: boolean;
}

/**
 * Lets the user pick the recording mode (push-to-talk / toggle / auto-stop) for a
 * single binding. Used by the Post-processing shortcut, whose mode is editable.
 */
export const BindingModeDropdown: React.FC<BindingModeDropdownProps> = ({
  bindingId,
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, changeBindingMode } = useSettings();

  const options = [
    {
      value: "push_to_talk" as RecordingMode,
      label: t("settings.general.recordingMode.options.push_to_talk"),
    },
    {
      value: "toggle" as RecordingMode,
      label: t("settings.general.recordingMode.options.toggle"),
    },
    {
      value: "auto_stop" as RecordingMode,
      label: t("settings.general.recordingMode.options.auto_stop"),
    },
  ];

  const currentValue: RecordingMode =
    settings?.bindings?.[bindingId]?.mode ?? "push_to_talk";

  return (
    <SettingContainer
      title={t("settings.general.recordingMode.label")}
      description={t("settings.general.recordingMode.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
    >
      <Dropdown
        options={options}
        selectedValue={currentValue}
        onSelect={(value) =>
          changeBindingMode(bindingId, value as RecordingMode)
        }
        disabled={false}
      />
    </SettingContainer>
  );
};
