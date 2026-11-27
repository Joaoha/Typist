import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  Copy,
  Eye,
  EyeOff,
  Play,
  RotateCcw,
  Star,
  Trash2,
} from "lucide-react";
import type { HistoryEntry } from "@/bindings";
import { AudioPlayer } from "../ui/AudioPlayer";
import { formatTime } from "./feedFormat";

const ActionButton: React.FC<{
  onClick: () => void;
  label: string;
  disabled?: boolean;
  active?: boolean;
  children: React.ReactNode;
}> = ({ onClick, label, disabled, active, children }) => (
  <button
    type="button"
    onClick={onClick}
    disabled={disabled}
    title={label}
    aria-label={label}
    className={`p-1.5 rounded-md transition-colors cursor-pointer disabled:cursor-not-allowed disabled:opacity-40 ${
      active
        ? "text-logo-primary"
        : "text-text/50 hover:text-text hover:bg-mid-gray/15"
    }`}
  >
    {children}
  </button>
);

interface FeedEntryProps {
  entry: HistoryEntry;
  onCopy: (text: string) => Promise<boolean>;
  onRetry: (id: number) => Promise<void>;
  onToggleSaved: (id: number) => void;
  onDelete: (id: number) => void;
  getAudioUrl: (fileName: string) => Promise<string | null>;
}

export const FeedEntry: React.FC<FeedEntryProps> = ({
  entry,
  onCopy,
  onRetry,
  onToggleSaved,
  onDelete,
  getAudioUrl,
}) => {
  const { t, i18n } = useTranslation();
  const [copied, setCopied] = useState(false);
  const [retrying, setRetrying] = useState(false);
  const [showOriginal, setShowOriginal] = useState(false);
  const [showPlayer, setShowPlayer] = useState(false);
  const [audioSrc, setAudioSrc] = useState<string | null>(null);
  // Mirrors audioSrc so the unmount cleanup sees the latest URL.
  const audioSrcRef = useRef<string | null>(null);

  // Linux playback uses blob URLs, which hold the whole WAV in memory until
  // revoked; release them when the player hides or the entry unmounts.
  const releaseAudio = useCallback(() => {
    const src = audioSrcRef.current;
    if (src?.startsWith("blob:")) URL.revokeObjectURL(src);
    audioSrcRef.current = null;
  }, []);
  useEffect(() => releaseAudio, [releaseAudio]);

  const raw = entry.transcription_text.trim();
  const edited = entry.post_processed_text?.trim() ?? "";
  const hasEdited = edited.length > 0 && edited !== raw;
  const hasText = raw.length > 0;
  const displayed = hasEdited && !showOriginal ? edited : raw;

  const togglePlayer = async () => {
    if (showPlayer) {
      setShowPlayer(false);
      setAudioSrc(null);
      releaseAudio();
      return;
    }
    const url = await getAudioUrl(entry.file_name);
    if (!url) return;
    releaseAudio();
    audioSrcRef.current = url;
    setAudioSrc(url);
    setShowPlayer(true);
  };

  const handleCopy = async () => {
    if (!displayed) return;
    if (await onCopy(displayed)) {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }
  };

  const handleRetry = async () => {
    setRetrying(true);
    try {
      await onRetry(entry.id);
    } finally {
      setRetrying(false);
    }
  };

  return (
    <div className="group relative flex gap-4 px-5 py-4 hover:bg-mid-gray/5 transition-colors">
      <div className="w-20 shrink-0 pt-0.5 flex flex-col gap-1">
        <span className="text-xs text-mid-gray tabular-nums">
          {formatTime(entry.timestamp, i18n.language)}
        </span>
        {entry.app_name && (
          <span
            className="text-[11px] text-mid-gray/80 truncate"
            title={t("home.feed.inApp", { app: entry.app_name })}
          >
            {entry.app_name}
          </span>
        )}
      </div>

      <div className="flex-1 min-w-0 flex flex-col gap-2">
        {hasEdited && showOriginal && !retrying && (
          <span className="self-start text-[10px] font-semibold uppercase tracking-wide px-1.5 py-0.5 rounded bg-mid-gray/15 text-mid-gray">
            {t("home.feed.originalBadge")}
          </span>
        )}
        <p
          className={`text-sm leading-relaxed whitespace-pre-wrap break-words ${
            retrying
              ? "text-mid-gray animate-pulse"
              : hasText
                ? "text-text/90 select-text cursor-text"
                : "text-mid-gray italic"
          }`}
        >
          {retrying
            ? t("home.feed.transcribing")
            : hasText
              ? displayed
              : t("home.feed.failed")}
        </p>
        {showPlayer && audioSrc && (
          <AudioPlayer src={audioSrc} autoPlay className="w-full max-w-md" />
        )}
      </div>

      <div className="shrink-0 flex items-start gap-0.5 opacity-60 group-hover:opacity-100 focus-within:opacity-100 transition-opacity">
        <ActionButton
          onClick={handleCopy}
          disabled={!hasText || retrying}
          label={copied ? t("home.feed.copied") : t("home.feed.copy")}
        >
          {copied ? <Check size={16} /> : <Copy size={16} />}
        </ActionButton>
        {hasEdited && (
          <ActionButton
            onClick={() => setShowOriginal((v) => !v)}
            disabled={retrying}
            active={showOriginal}
            label={
              showOriginal
                ? t("home.feed.showEdited")
                : t("home.feed.showOriginal")
            }
          >
            {showOriginal ? <EyeOff size={16} /> : <Eye size={16} />}
          </ActionButton>
        )}
        <ActionButton
          onClick={togglePlayer}
          active={showPlayer}
          label={showPlayer ? t("home.feed.hidePlayer") : t("home.feed.play")}
        >
          <Play size={16} />
        </ActionButton>
        <ActionButton
          onClick={handleRetry}
          disabled={retrying}
          label={t("home.feed.retry")}
        >
          <RotateCcw size={16} className={retrying ? "animate-spin" : ""} />
        </ActionButton>
        <ActionButton
          onClick={() => onToggleSaved(entry.id)}
          disabled={retrying}
          active={entry.saved}
          label={entry.saved ? t("home.feed.unsave") : t("home.feed.save")}
        >
          <Star size={16} fill={entry.saved ? "currentColor" : "none"} />
        </ActionButton>
        <ActionButton
          onClick={() => onDelete(entry.id)}
          disabled={retrying}
          label={t("home.feed.delete")}
        >
          <Trash2 size={16} />
        </ActionButton>
      </div>
    </div>
  );
};
