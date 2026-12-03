import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { TooltipProvider } from "@vector-im/compound-web";

import "@fontsource/inter/400.css";
import "@fontsource/inter/500.css";
import "@fontsource/inter/600.css";
import "@fontsource/inter/700.css";
import "@fontsource/inconsolata/400.css";
import "@fontsource/inconsolata/600.css";
import "@vector-im/compound-design-tokens/assets/web/css/compound-design-tokens.css";
import "@vector-im/compound-web/dist/style.css";
import "./styles.css";

import { getCurrentWindow } from "@tauri-apps/api/window";

import { App } from "./App";
import { inTauri } from "./api";
import { TrayPopover } from "./TrayPopover";

// One bundle, two windows: the tray popover and the main window.
const isTray = inTauri() && getCurrentWindow().label === "tray";
if (isTray) document.documentElement.classList.add("gh-tray-root");

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <TooltipProvider>
      {isTray ? <TrayPopover /> : <App />}
    </TooltipProvider>
  </StrictMode>,
);
