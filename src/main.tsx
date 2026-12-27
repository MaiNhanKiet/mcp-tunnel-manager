import "@fontsource-variable/nunito/wght.css";
import "@fontsource-variable/baloo-2/wght.css";
import React from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";

// The tray panel is a second, tiny window of the same page (see src-tauri/src/tray.rs).
const tray = window.location.hash === "#tray";
document.documentElement.classList.toggle("tray", tray);
void (tray ? import("./components/tray-panel") : import("./App")).then(({ default: View }) =>
  createRoot(document.getElementById("root")!).render(<React.StrictMode><View /></React.StrictMode>));
