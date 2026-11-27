import React from "react";
import ReactDOM from "react-dom/client";
import { platform } from "@tauri-apps/plugin-os";
import TransformPicker from "./TransformPicker";
import "@/App.css";
import "@/i18n";

document.documentElement.dataset.platform = platform();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <TransformPicker />
  </React.StrictMode>,
);
