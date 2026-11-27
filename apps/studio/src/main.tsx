import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles/index.css";
import "./ui";
import App from "./App";
import { app } from "./lib/store";
import { boot } from "./lib/sync";
import { applyTheme } from "./lib/theme";

// Apply the saved theme before the first paint.
applyTheme(app.get().ui.theme);
boot();

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
