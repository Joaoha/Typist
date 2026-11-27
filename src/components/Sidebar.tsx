import React from "react";
import { useTranslation } from "react-i18next";
import {
  BarChart3,
  BookA,
  Cog,
  FlaskConical,
  History,
  House,
  Info,
  Settings,
  Sparkles,
  Cpu,
  Users,
  TextQuote,
  Palette,
  WandSparkles,
  NotebookPen,
  Send,
} from "lucide-react";
import TypistTextLogo from "./icons/TypistTextLogo";
import TypistMark from "./icons/TypistMark";
import { useSettings } from "../hooks/useSettings";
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
  "insights",
  "dictionary",
  "snippets",
  "style",
  "transforms",
  "scratchpad",
];

/**
 * Section registry. To add a page, append an entry here: its key decides the
 * slot (see `MAIN_NAV_ORDER`), and `placement` overrides the default.
 */
export const SECTIONS_CONFIG = {
  general: {
    labelKey: "sidebar.general",
    icon: TypistMark,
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
    icon: BookA,
    component: DictionaryView,
    enabled: () => true,
    placement: "main",
  },
  snippets: {
    labelKey: "sidebar.snippets",
    icon: TextQuote,
    component: SnippetsSettings,
    enabled: () => true,
    placement: "main",
  },
  style: {
    labelKey: "sidebar.style",
    icon: Palette,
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
    icon: NotebookPen,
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
    aria-current={active ? "page" : undefined}
    className={`flex gap-3 items-center px-3 py-2 w-full rounded-lg text-start cursor-pointer transition-colors ${
      active
        ? "bg-logo-primary/20 text-text font-semibold"
        : "text-text/75 hover:bg-mid-gray/15 hover:text-text"
    }`}
  >
    <Icon width={18} height={18} size={18} className="shrink-0" />
    <span className="text-sm truncate" title={label}>
      {label}
    </span>
  </button>
);

export const Sidebar: React.FC<SidebarProps> = ({
  activeSection,
  onSectionChange,
  onOpenSettings,
}) => {
  const { t } = useTranslation();
  const { settings } = useSettings();
  const sections = mainSections(settings);
  const inSettings = isSettingsSection(activeSection);

  return (
    <nav
      aria-label={t("sidebar.navigation")}
      className="flex flex-col w-52 shrink-0 h-full border-e border-mid-gray/15 bg-mid-gray/5 px-3 pb-3"
    >
      <div className="px-2 pt-5 pb-4">
        <TypistTextLogo width={110} />
      </div>
      <div className="flex flex-col gap-0.5 flex-1 overflow-y-auto">
        {sections.map((section) => (
          <NavItem
            key={section.id}
            testId={`nav-${section.id}`}
            label={t(section.labelKey)}
            icon={section.icon}
            active={activeSection === section.id}
            onClick={() => onSectionChange(section.id)}
          />
        ))}
      </div>
      <div className="pt-3 border-t border-mid-gray/15">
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
