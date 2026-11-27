import React, { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Page } from "../../shell/Page";
import { toast } from "sonner";
import { commands, type Transform } from "@/bindings";
import {
  Dropdown,
  SettingContainer,
  SettingsGroup,
  Textarea,
  ToggleSwitch,
} from "@/components/ui";
import { Alert } from "../../ui/Alert";
import Badge from "../../ui/Badge";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { ShortcutInput } from "../ShortcutInput";
import { useSettings } from "../../../hooks/useSettings";
import {
  transformBindingId,
  transformDescription,
  transformName,
} from "./transformLabels";

const AFTER_DICTATION_OFF = "__off__";

interface Draft {
  id: string | null;
  name: string;
  prompt: string;
}

const errorText = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

interface TransformEditorProps {
  draft: Draft;
  onChange: (draft: Draft) => void;
  onSave: () => void;
  onCancel: () => void;
  saving: boolean;
}

const TransformEditor: React.FC<TransformEditorProps> = ({
  draft,
  onChange,
  onSave,
  onCancel,
  saving,
}) => {
  const { t } = useTranslation();
  const canSave = draft.name.trim() !== "" && draft.prompt.trim() !== "";

  return (
    <div className="space-y-3 px-4 py-3">
      <div className="space-y-2 flex flex-col">
        <label className="text-sm font-semibold">
          {t("transforms.nameLabel")}
        </label>
        <Input
          type="text"
          value={draft.name}
          onChange={(e) => onChange({ ...draft, name: e.target.value })}
          placeholder={t("transforms.namePlaceholder")}
          variant="compact"
          maxLength={60}
        />
      </div>
      <div className="space-y-2 flex flex-col">
        <label className="text-sm font-semibold">
          {t("transforms.promptLabel")}
        </label>
        <Textarea
          value={draft.prompt}
          onChange={(e) => onChange({ ...draft, prompt: e.target.value })}
          placeholder={t("transforms.promptPlaceholder")}
        />
      </div>
      <div className="flex gap-2">
        <Button
          variant="primary"
          size="md"
          onClick={onSave}
          disabled={!canSave || saving}
        >
          {t("transforms.save")}
        </Button>
        <Button variant="secondary" size="md" onClick={onCancel}>
          {t("transforms.cancel")}
        </Button>
      </div>
    </div>
  );
};

interface TransformRowProps {
  transform: Transform;
  hasShortcut: boolean;
  onToggleShortcut: (transform: Transform) => void;
  onEdit: (transform: Transform) => void;
  onDelete: (transform: Transform) => void;
}

const TransformRow: React.FC<TransformRowProps> = ({
  transform,
  hasShortcut,
  onToggleShortcut,
  onEdit,
  onDelete,
}) => {
  const { t } = useTranslation();
  const [confirmingDelete, setConfirmingDelete] = useState(false);

  return (
    <div className="px-4 py-3 space-y-2">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <div className="flex items-center gap-2">
            <p className="text-sm font-medium truncate">
              {transformName(t, transform)}
            </p>
            {transform.built_in && (
              <Badge variant="secondary">{t("transforms.builtInBadge")}</Badge>
            )}
          </div>
          <p className="text-xs text-mid-gray line-clamp-2">
            {transformDescription(t, transform)}
          </p>
        </div>
        <div className="flex shrink-0 gap-1">
          <Button
            variant="secondary"
            size="sm"
            onClick={() => onToggleShortcut(transform)}
          >
            {hasShortcut
              ? t("transforms.removeShortcut")
              : t("transforms.addShortcut")}
          </Button>
          {!transform.built_in && (
            <>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => onEdit(transform)}
              >
                {t("transforms.edit")}
              </Button>
              {confirmingDelete ? (
                <Button
                  variant="danger"
                  size="sm"
                  onClick={() => onDelete(transform)}
                  onBlur={() => setConfirmingDelete(false)}
                >
                  {t("transforms.confirmDelete")}
                </Button>
              ) : (
                <Button
                  variant="danger-ghost"
                  size="sm"
                  onClick={() => setConfirmingDelete(true)}
                >
                  {t("transforms.delete")}
                </Button>
              )}
            </>
          )}
        </div>
      </div>
      {hasShortcut && (
        <ShortcutInput
          shortcutId={transformBindingId(transform.id)}
          descriptionMode="tooltip"
        />
      )}
    </div>
  );
};

export const TransformsSettings: React.FC = () => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, refreshSettings } =
    useSettings();
  const [transforms, setTransforms] = useState<Transform[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [saving, setSaving] = useState(false);

  const bindings = getSetting("bindings") || {};
  const postProcessEnabled = getSetting("post_process_enabled") ?? false;
  const commandModeEnabled = getSetting("command_mode_enabled") ?? false;
  const afterDictationId = getSetting("transform_after_dictation_id") ?? null;

  const loadTransforms = useCallback(async () => {
    try {
      setTransforms(await commands.getTransforms());
    } catch (error) {
      console.error("Failed to load transforms:", error);
    }
  }, []);

  useEffect(() => {
    loadTransforms();
  }, [loadTransforms]);

  const handleSave = async () => {
    if (!draft) return;
    setSaving(true);
    try {
      const result = draft.id
        ? await commands.updateCustomTransform(
            draft.id,
            draft.name,
            draft.prompt,
          )
        : await commands.addCustomTransform(draft.name, draft.prompt);
      if (result.status === "error") throw new Error(result.error);
      setDraft(null);
      await Promise.all([loadTransforms(), refreshSettings()]);
    } catch (error) {
      toast.error(
        t("transforms.errors.saveFailed", { error: errorText(error) }),
      );
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (transform: Transform) => {
    try {
      const result = await commands.deleteCustomTransform(transform.id);
      if (result.status === "error") throw new Error(result.error);
      if (draft?.id === transform.id) setDraft(null);
      await Promise.all([loadTransforms(), refreshSettings()]);
    } catch (error) {
      toast.error(
        t("transforms.errors.saveFailed", { error: errorText(error) }),
      );
    }
  };

  const handleToggleShortcut = async (transform: Transform) => {
    const enable = !bindings[transformBindingId(transform.id)];
    try {
      const result = await commands.setTransformShortcut(transform.id, enable);
      if (result.status === "error") throw new Error(result.error);
      await refreshSettings();
    } catch (error) {
      toast.error(
        t("transforms.errors.shortcutFailed", { error: errorText(error) }),
      );
    }
  };

  const afterDictationOptions = [
    { value: AFTER_DICTATION_OFF, label: t("transforms.afterDictation.none") },
    ...transforms.map((transform) => ({
      value: transform.id,
      label: transformName(t, transform),
    })),
  ];

  return (
    <Page title={t("sidebar.transforms")}>
      <div className="flex flex-col gap-9">
        {!postProcessEnabled && (
          <Alert variant="info">{t("transforms.setupNeeded")}</Alert>
        )}

        <SettingsGroup
          title={t("transforms.shortcutGroup")}
          description={t("transforms.howTo")}
        >
          <ShortcutInput shortcutId="transform_picker" grouped={true} />
        </SettingsGroup>

        <SettingsGroup title={t("transforms.listGroup")}>
          {transforms.map((transform) => (
            <TransformRow
              key={transform.id}
              transform={transform}
              hasShortcut={!!bindings[transformBindingId(transform.id)]}
              onToggleShortcut={handleToggleShortcut}
              onEdit={(item) =>
                setDraft({ id: item.id, name: item.name, prompt: item.prompt })
              }
              onDelete={handleDelete}
            />
          ))}
          {draft ? (
            <TransformEditor
              draft={draft}
              onChange={setDraft}
              onSave={handleSave}
              onCancel={() => setDraft(null)}
              saving={saving}
            />
          ) : (
            <div className="px-4 py-3">
              <Button
                variant="primary"
                size="md"
                onClick={() => setDraft({ id: null, name: "", prompt: "" })}
              >
                {t("transforms.create")}
              </Button>
            </div>
          )}
        </SettingsGroup>

        <SettingsGroup title={t("transforms.afterDictation.title")}>
          <SettingContainer
            title={t("transforms.afterDictation.title")}
            description={t("transforms.afterDictation.description")}
            descriptionMode="tooltip"
            layout="horizontal"
            grouped={true}
          >
            <Dropdown
              options={afterDictationOptions}
              selectedValue={afterDictationId ?? AFTER_DICTATION_OFF}
              onSelect={(value) =>
                updateSetting(
                  "transform_after_dictation_id",
                  value === AFTER_DICTATION_OFF ? null : value,
                )
              }
              disabled={isUpdating("transform_after_dictation_id")}
            />
          </SettingContainer>
        </SettingsGroup>

        <SettingsGroup title={t("transforms.commandMode.groupTitle")}>
          <ToggleSwitch
            checked={commandModeEnabled}
            onChange={(enabled) =>
              updateSetting("command_mode_enabled", enabled)
            }
            isUpdating={isUpdating("command_mode_enabled")}
            label={t("transforms.commandMode.toggleLabel")}
            description={t("transforms.commandMode.toggleDescription")}
            descriptionMode="inline"
            grouped={true}
          />
          {commandModeEnabled && (
            <ShortcutInput shortcutId="command_mode" grouped={true} />
          )}
        </SettingsGroup>
      </div>
    </Page>
  );
};
