import type { TFunction } from "i18next";
import type { Transform } from "@/bindings";

/** Prefix of per-transform shortcut bindings (see transforms/registry.rs). */
export const TRANSFORM_BINDING_PREFIX = "transform_run_";

export const transformBindingId = (transformId: string): string =>
  `${TRANSFORM_BINDING_PREFIX}${transformId}`;

/** Built-ins are translated; custom transforms show the user's own name. */
export const transformName = (t: TFunction, transform: Transform): string =>
  transform.built_in
    ? t(`transforms.builtIn.${transform.id}.name`, {
        defaultValue: transform.name,
      })
    : transform.name;

export const transformDescription = (
  t: TFunction,
  transform: Transform,
): string =>
  transform.built_in
    ? t(`transforms.builtIn.${transform.id}.description`, {
        defaultValue: "",
      })
    : transform.prompt;
