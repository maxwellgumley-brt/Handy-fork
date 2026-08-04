import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  MicrophoneIcon,
  TranscriptionIcon,
  CancelIcon,
} from "../components/icons";
import "./RecordingOverlay.css";
import { commands } from "@/bindings";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { getLanguageDirection } from "@/lib/utils/rtl";

type OverlayState = "recording" | "transcribing" | "processing";

const RecordingOverlay: React.FC = () => {
  const { t } = useTranslation();
  const [isVisible, setIsVisible] = useState(false);
  const [state, setState] = useState<OverlayState>("recording");
  const [levels, setLevels] = useState<number[]>(Array(16).fill(0));
  const [partial, setPartial] = useState<string>("");
  const [accel, setAccel] = useState<string>("");
  const [layout, setLayout] = useState<{ canvas: boolean; anchor: string }>({
    canvas: false,
    anchor: "bottom",
  });
  const smoothedLevelsRef = useRef<number[]>(Array(16).fill(0));
  const partialRef = useRef<HTMLDivElement>(null);
  const wideRef = useRef(false);
  const direction = getLanguageDirection(i18n.language);

  // Shrink the overlay back to the pill when the live transcript goes away.
  const shrinkOverlay = () => {
    if (wideRef.current) {
      wideRef.current = false;
      commands.setOverlayStreaming(false).catch(() => {});
    }
  };

  // Enlarge for streaming + keep the newest words in view as text grows.
  useEffect(() => {
    const hasText = partial.trim().length > 0;
    if (hasText && !wideRef.current) {
      wideRef.current = true;
      commands.setOverlayStreaming(true).catch(() => {});
    }
    if (hasText && partialRef.current) {
      const el = partialRef.current;
      el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
    }
  }, [partial]);

  // Forward keystrokes to the backend while the overlay is on screen.
  //
  // Under Wayland the compositor gives the overlay keyboard focus for as long
  // as it is mapped, and an app cannot grab keys globally there, so this is the
  // only place Finish/Cancel keys can be observed. Scoped to while the overlay
  // is visible, which is exactly when those keys mean anything.
  useEffect(() => {
    if (!isVisible) return;
    const onKeyDown = (event: KeyboardEvent) => {
      invoke("overlay_key_pressed", { code: event.code }).catch(() => {});
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isVisible]);

  useEffect(() => {
    const setupEventListeners = async () => {
      // Listen for show-overlay event from Rust
      const unlistenShow = await listen("show-overlay", async (event) => {
        // Sync language from settings each time overlay is shown
        await syncLanguageFromSettings();
        const overlayState = event.payload as OverlayState;
        setState(overlayState);
        setPartial(""); // reset live transcript for a new recording
        setIsVisible(true);
        // Leaving the recording state (e.g. transcribing) → no more live text.
        if (overlayState !== "recording") {
          shrinkOverlay();
        }
      });

      // Listen for hide-overlay event from Rust
      const unlistenHide = await listen("hide-overlay", () => {
        setIsVisible(false);
        setPartial("");
        shrinkOverlay();
      });

      // Listen for live (streaming) partial transcript updates
      const unlistenPartial = await listen<string>(
        "transcription-partial",
        (event) => {
          setPartial((event.payload as string) ?? "");
        },
      );

      // Which accelerator the streaming model is on (GPU normally, CPU during
      // the post-resume cooldown) — surfaced as a small badge.
      const unlistenAccel = await listen<string>("streaming-accel", (event) => {
        setAccel((event.payload as string) ?? "");
      });

      // On Wayland without layer-shell the surface covers the whole monitor
      // because the window cannot be positioned, so the pill is anchored with
      // CSS instead.
      const unlistenLayout = await listen<{ canvas: boolean; anchor: string }>(
        "overlay-layout",
        (event) => {
          if (event.payload) {
            setLayout(event.payload);
          }
        },
      );

      // Listen for mic-level updates
      const unlistenLevel = await listen<number[]>("mic-level", (event) => {
        const newLevels = event.payload as number[];

        // Apply smoothing to reduce jitter
        const smoothed = smoothedLevelsRef.current.map((prev, i) => {
          const target = newLevels[i] || 0;
          return prev * 0.7 + target * 0.3; // Smooth transition
        });

        smoothedLevelsRef.current = smoothed;
        setLevels(smoothed.slice(0, 9));
      });

      // Cleanup function
      return () => {
        unlistenShow();
        unlistenHide();
        unlistenLevel();
        unlistenPartial();
        unlistenAccel();
        unlistenLayout();
      };
    };

    setupEventListeners();
  }, []);

  const getIcon = () => {
    if (state === "recording") {
      return <MicrophoneIcon />;
    } else {
      return <TranscriptionIcon />;
    }
  };

  return (
    <div
      className={`overlay-wrapper ${layout.canvas ? "canvas" : ""} anchor-${layout.anchor}`}
    >
      <div
        dir={direction}
        className={`recording-overlay ${isVisible ? "fade-in" : ""} ${
          state === "recording" && partial.trim().length > 0 ? "streaming" : ""
        }`}
      >
        <div className="overlay-left">
          {getIcon()}
          {state === "recording" && accel && (
            <span className={`accel-badge accel-${accel}`}>
              {accel.toUpperCase()}
            </span>
          )}
        </div>

        <div className="overlay-middle">
          {state === "recording" && partial.trim().length > 0 && (
            <div className="partial-transcript" ref={partialRef}>
              {partial}
            </div>
          )}
          {state === "recording" && partial.trim().length === 0 && (
            <div className="bars-container">
              {levels.map((v, i) => (
                <div
                  key={i}
                  className="bar"
                  style={{
                    height: `${Math.min(20, 4 + Math.pow(v, 0.7) * 16)}px`, // Cap at 20px max height
                    transition: "height 60ms ease-out, opacity 120ms ease-out",
                    opacity: Math.max(0.2, v * 1.7), // Minimum opacity for visibility
                  }}
                />
              ))}
            </div>
          )}
          {state === "transcribing" && (
            <div className="transcribing-text">{t("overlay.transcribing")}</div>
          )}
          {state === "processing" && (
            <div className="transcribing-text">{t("overlay.processing")}</div>
          )}
        </div>

        <div className="overlay-right">
          {state === "recording" && (
            <div
              className="cancel-button"
              onClick={() => {
                commands.cancelOperation();
              }}
            >
              <CancelIcon />
            </div>
          )}
        </div>
      </div>
    </div>
  );
};

export default RecordingOverlay;
