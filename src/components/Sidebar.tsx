import React, { useEffect, useId } from "react";
import { useTranslation } from "react-i18next";
import {
  BarChart3,
  BookOpen,
  Cog,
  FlaskConical,
  History,
  House,
  Info,
  Scissors,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Cpu,
  StickyNote,
  Type,
  Users,
  WandSparkles,
  Send,
} from "lucide-react";
import { Lockup } from "./brand/Lockup";
import { useSettings } from "../hooks/useSettings";
import { useAgentSystemStore } from "../stores/agentSystemStore";
import { serverDisplayName } from "./agent-system/agentSystemUtils";
import Badge from "./ui/Badge";
import {
  GeneralSettings,
  AdvancedSettings,
  HistorySettings,
  MeetingsSettings,
  DebugSettings,
  AboutSettings,
  PostProcessingSettings,
  ModelsSettings,
  SnippetsSettings,
  StyleSettings,
  TransformsSettings,
  ScratchpadSettings,
} from "./settings";
import { HomeView } from "./home/HomeView";
import { InsightsView } from "./insights/InsightsView";
import { DictionaryView } from "./dictionary/DictionaryView";
import { AgentSystemSettings } from "./agent-system/AgentSystemSettings";

export type SidebarSection = keyof typeof SECTIONS_CONFIG;

interface IconProps {
  width?: number | string;
  height?: number | string;
  size?: number | string;
  className?: string;
  [key: string]: any;
}

/**
 * Where a section appears in the app shell:
 * - "main": a top-level sidebar entry (Home, Meetings, Insights, ...).
 * - "settings": a tab inside the Settings page.
 */
export type SectionPlacement = "main" | "settings";

export interface SectionConfig {
  labelKey: string;
  icon: React.ComponentType<IconProps>;
  component: React.ComponentType;
  enabled: (settings: any) => boolean;
  /**
   * Defaults to "main" for keys listed in `MAIN_NAV_ORDER`, otherwise
   * "settings".
   */
  placement?: SectionPlacement;
}

/**
 * The fixed order of top-level sidebar entries. A slot only appears once a
 * section with that key is registered in `SECTIONS_CONFIG` (and enabled), so
 * features built elsewhere just add their entry below. Main sections not
 * listed here are shown after these, in registration order.
 */
export const MAIN_NAV_ORDER: readonly string[] = [
  "home",
  "meetings",
  "scratchpad",
  "insights",
  "dictionary",
  "snippets",
  "style",
  "transforms",
];

/**
 * Top-level entries shown under the sidebar's "Writing" heading. Every other
 * main section sits in the first, unlabelled group. Order within each group
 * still comes from `MAIN_NAV_ORDER`.
 */
export const WRITING_NAV_GROUP: readonly string[] = [
  "dictionary",
  "snippets",
  "style",
  "transforms",
];

/**
 * Section registry. To add a page, append an entry here: its key decides the
 * slot (see `MAIN_NAV_ORDER`), and `placement` overrides the default. Every
 * main page renders the shared `Page` frame as its root; settings tabs render
 * inside the Settings page and must not add their own frame or heading.
 */
export const SECTIONS_CONFIG = {
  general: {
    labelKey: "sidebar.general",
    icon: SlidersHorizontal,
    component: GeneralSettings,
    enabled: () => true,
  },
  models: {
    labelKey: "sidebar.models",
    icon: Cpu,
    component: ModelsSettings,
    enabled: () => true,
  },
  advanced: {
    labelKey: "sidebar.advanced",
    icon: Cog,
    component: AdvancedSettings,
    enabled: () => true,
  },
  history: {
    labelKey: "sidebar.history",
    icon: History,
    component: HistorySettings,
    enabled: () => true,
  },
  meetings: {
    labelKey: "sidebar.meetings",
    icon: Users,
    component: MeetingsSettings,
    enabled: () => true,
    placement: "main",
  },
  postprocessing: {
    labelKey: "sidebar.postProcessing",
    icon: Sparkles,
    component: PostProcessingSettings,
    enabled: (settings) => settings?.post_process_enabled ?? false,
  },
  debug: {
    labelKey: "sidebar.debug",
    icon: FlaskConical,
    component: DebugSettings,
    enabled: (settings) => settings?.debug_mode ?? false,
  },
  about: {
    labelKey: "sidebar.about",
    icon: Info,
    component: AboutSettings,
    enabled: () => true,
  },
  home: {
    labelKey: "sidebar.home",
    icon: House,
    component: HomeView,
    enabled: () => true,
    placement: "main",
  },
  insights: {
    labelKey: "sidebar.insights",
    icon: BarChart3,
    component: InsightsView,
    enabled: () => true,
    placement: "main",
  },
  dictionary: {
    labelKey: "sidebar.dictionary",
    icon: BookOpen,
    component: DictionaryView,
    enabled: () => true,
    placement: "main",
  },
  snippets: {
    labelKey: "sidebar.snippets",
    icon: Scissors,
    component: SnippetsSettings,
    enabled: () => true,
    placement: "main",
  },
  style: {
    labelKey: "sidebar.style",
    icon: Type,
    component: StyleSettings,
    enabled: () => true,
    placement: "main",
  },
  transforms: {
    labelKey: "sidebar.transforms",
    icon: WandSparkles,
    component: TransformsSettings,
    enabled: () => true,
    placement: "main",
  },
  scratchpad: {
    labelKey: "sidebar.scratchpad",
    icon: StickyNote,
    component: ScratchpadSettings,
    enabled: () => true,
    placement: "main",
  },
  agentSystem: {
    labelKey: "agentSystem.sidebar",
    icon: Send,
    component: AgentSystemSettings,
    enabled: () => true,
    placement: "settings",
  },
} as const satisfies Record<string, SectionConfig>;

export const DEFAULT_SECTION: SidebarSection = "home";
export const DEFAULT_SETTINGS_SECTION: SidebarSection = "general";

export interface ResolvedSection extends SectionConfig {
  id: SidebarSection;
  placement: SectionPlacement;
}

const placementOf = (id: string, config: SectionConfig): SectionPlacement =>
  config.placement ?? (MAIN_NAV_ORDER.includes(id) ? "main" : "settings");

/** Every registered section with its resolved placement. */
export const allSections = (): ResolvedSection[] =>
  (Object.entries(SECTIONS_CONFIG) as [SidebarSection, SectionConfig][]).map(
    ([id, config]) => ({ ...config, id, placement: placementOf(id, config) }),
  );

export const isSettingsSection = (id: SidebarSection): boolean =>
  placementOf(id, SECTIONS_CONFIG[id] as SectionConfig) === "settings";

/** Enabled top-level sections in sidebar order. */
export const mainSections = (settings: unknown): ResolvedSection[] => {
  const rank = (id: string) => {
    const i = MAIN_NAV_ORDER.indexOf(id);
    return i === -1 ? MAIN_NAV_ORDER.length : i;
  };
  return allSections()
    .filter((s) => s.placement === "main" && s.enabled(settings))
    .map((s, index) => ({ s, index }))
    .sort((a, b) => rank(a.s.id) - rank(b.s.id) || a.index - b.index)
    .map(({ s }) => s);
};

/** Enabled Settings tabs in registration order. */
export const settingsSections = (settings: unknown): ResolvedSection[] =>
  allSections().filter(
    (s) => s.placement === "settings" && s.enabled(settings),
  );

interface SidebarProps {
  activeSection: SidebarSection;
  onSectionChange: (section: SidebarSection) => void;
  /** Called for the Settings entry; opens the last-used settings tab. */
  onOpenSettings: () => void;
}

const NavItem: React.FC<{
  label: string;
  icon: React.ComponentType<IconProps>;
  active: boolean;
  onClick: () => void;
  testId: string;
}> = ({ label, icon: Icon, active, onClick, testId }) => (
  <button
    type="button"
    onClick={onClick}
    data-testid={testId}
    data-active={active}
    aria-current={active ? "page" : undefined}
    className="ty-nav-item shrink-0"
  >
    <Icon width={16} height={16} size={16} className="shrink-0" />
    <span className="truncate" title={label}>
      {label}
    </span>
  </button>
);

/**
 * The Agent System connection: the deployment's name with a Connected or
 * Not connected badge, and the connected account. Opens its settings.
 * Hidden when the connector cannot be used at all (no server set, or turned
 * off by policy).
 */
const ConnectionRow: React.FC<{ onOpen: () => void }> = ({ onOpen }) => {
  const { t } = useTranslation();
  const status = useAgentSystemStore((s) => s.status);
  const stateId = useId();

  if (!status || status.blocked_by_policy || !status.server_url) return null;

  const name = serverDisplayName(t, status);
  const account = status.paired
    ? status.user?.email || status.user?.display_name || null
    : null;
  const label = t("sidebar.connection.open", { name });

  return (
    <button
      type="button"
      onClick={onOpen}
      data-testid="nav-connection"
      data-connected={status.paired}
      title={label}
      aria-label={label}
      aria-describedby={stateId}
      className="ty-nav-item shrink-0 py-1.5"
    >
      <span className="min-w-0 flex-1 leading-tight">
        <span className="flex min-w-0 items-center gap-2">
          <span className="min-w-0 flex-1 truncate text-ink">{name}</span>
          <span id={stateId} data-testid="connection-badge">
            <Badge
              variant="status"
              tone={status.paired ? "positive" : "neutral"}
            >
              {status.paired
                ? t("sidebar.connection.connected")
                : t("sidebar.connection.notConnected")}
            </Badge>
          </span>
        </span>
        {account && (
          <span className="mt-0.5 block truncate text-[12px] font-normal">
            {account}
          </span>
        )}
      </span>
    </button>
  );
};

export const Sidebar: React.FC<SidebarProps> = ({
  activeSection,
  onSectionChange,
  onOpenSettings,
}) => {
  const { t } = useTranslation();
  const { settings } = useSettings();
  const brandName = useAgentSystemStore((s) => s.status?.brand_name);
  const refreshStatus = useAgentSystemStore((s) => s.refreshStatus);
  const sections = mainSections(settings);
  const primary = sections.filter((s) => !WRITING_NAV_GROUP.includes(s.id));
  const writing = sections.filter((s) => WRITING_NAV_GROUP.includes(s.id));
  const inSettings = isSettingsSection(activeSection);

  // The edition sub-line and the connection row both come from the Agent
  // System status.
  useEffect(() => {
    refreshStatus();
  }, [refreshStatus]);

  const renderItem = (section: ResolvedSection) => (
    <NavItem
      key={section.id}
      testId={`nav-${section.id}`}
      label={t(section.labelKey)}
      icon={section.icon}
      active={activeSection === section.id}
      onClick={() => onSectionChange(section.id)}
    />
  );

  return (
    <nav
      aria-label={t("sidebar.navigation")}
      className="flex h-full w-[224px] shrink-0 flex-col border-e border-line bg-paper px-3 pb-3"
    >
      <div className="flex h-[68px] shrink-0 items-center px-2">
        <Lockup host={brandName} />
      </div>
      {/* The 1px padding keeps the active item's outline from being clipped. */}
      <div className="-m-px flex min-h-0 flex-1 flex-col overflow-y-auto p-px">
        <div className="flex flex-col gap-0.5">{primary.map(renderItem)}</div>
        {writing.length > 0 && (
          <>
            <div className="ty-eyebrow mb-1.5 mt-6 px-2.5">
              {t("sidebar.writing")}
            </div>
            <div className="flex flex-col gap-0.5">
              {writing.map(renderItem)}
            </div>
          </>
        )}
      </div>
      <div className="flex shrink-0 flex-col gap-0.5 pt-3">
        <ConnectionRow onOpen={() => onSectionChange("agentSystem")} />
        <NavItem
          testId="nav-settings"
          label={t("sidebar.settings")}
          icon={Settings}
          active={inSettings}
          onClick={onOpenSettings}
        />
      </div>
    </nav>
  );
};
