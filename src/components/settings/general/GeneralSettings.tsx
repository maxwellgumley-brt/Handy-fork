import React from "react";
import { useTranslation } from "react-i18next";
import { type } from "@tauri-apps/plugin-os";
import { MicrophoneSelector } from "../MicrophoneSelector";
import { ShortcutInput } from "../ShortcutInput";
import { SettingsGroup } from "../../ui/SettingsGroup";
import { OutputDeviceSelector } from "../OutputDeviceSelector";
import { AutoStopSilence } from "../AutoStopSilence";
import { AudioFeedback } from "../AudioFeedback";
import { useSettings } from "../../../hooks/useSettings";
import { VolumeSlider } from "../VolumeSlider";
import { MuteWhileRecording } from "../MuteWhileRecording";
import { ModelSettingsCard } from "./ModelSettingsCard";

export const GeneralSettings: React.FC = () => {
  const { t } = useTranslation();
  const { audioFeedbackEnabled, settings } = useSettings();
  const isLinux = type() === "linux";

  const bindings = settings?.bindings ?? {};
  const isBound = (id: string) => !!bindings[id]?.current_binding?.trim();
  // Cancel is only useful when a non-push-to-talk binding is in use (PTT cancels
  // by releasing the key). Hidden on Linux due to dynamic-shortcut instability.
  const postProcessNonPtt =
    isBound("transcribe_with_post_process") &&
    bindings["transcribe_with_post_process"]?.mode !== "push_to_talk";
  const needsCancel =
    isBound("transcribe_toggle") ||
    isBound("transcribe_auto_stop") ||
    postProcessNonPtt;

  return (
    <div className="max-w-3xl w-full mx-auto space-y-6">
      <SettingsGroup title={t("settings.general.title")}>
        <ShortcutInput shortcutId="transcribe" grouped={true} />
        <ShortcutInput shortcutId="transcribe_toggle" grouped={true} />
        <ShortcutInput shortcutId="transcribe_auto_stop" grouped={true} />
        <AutoStopSilence descriptionMode="tooltip" grouped={true} />
        {!isLinux && needsCancel && (
          <ShortcutInput shortcutId="cancel" grouped={true} />
        )}
      </SettingsGroup>
      <ModelSettingsCard />
      <SettingsGroup title={t("settings.sound.title")}>
        <MicrophoneSelector descriptionMode="tooltip" grouped={true} />
        <MuteWhileRecording descriptionMode="tooltip" grouped={true} />
        <AudioFeedback descriptionMode="tooltip" grouped={true} />
        <OutputDeviceSelector
          descriptionMode="tooltip"
          grouped={true}
          disabled={!audioFeedbackEnabled}
        />
        <VolumeSlider disabled={!audioFeedbackEnabled} />
      </SettingsGroup>
    </div>
  );
};
