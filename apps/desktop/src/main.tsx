import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { InterfacePreferencesProvider } from "./InterfacePreferences";
import "./styles.css";

const root = document.getElementById("root");
if (!root) throw new Error("应用容器缺失");
createRoot(root).render(<StrictMode><InterfacePreferencesProvider><App /></InterfacePreferencesProvider></StrictMode>);
