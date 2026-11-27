import React from "react";
import ReactDOM from "react-dom/client";
import SnipOverlay from "./SnipOverlay";
import "@/App.css";
import "@/i18n";
import { initAccentTheme } from "@/lib/theme";

initAccentTheme();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <SnipOverlay />
  </React.StrictMode>,
);
