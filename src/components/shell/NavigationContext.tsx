import { createContext, useContext } from "react";

export interface Navigation {
  /** Switch to a registered section by its `SECTIONS_CONFIG` key. */
  navigate: (section: string) => void;
}

export const NavigationContext = createContext<Navigation | null>(null);

/** Shell navigation, or null outside the main window shell. */
export const useNavigation = (): Navigation | null =>
  useContext(NavigationContext);
