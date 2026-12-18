import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App";
import { NotifyPopupView } from "./components/NotifyPopupView";
import { NudgePopupView } from "./components/NudgePopupView";

const params = new URLSearchParams(window.location.search);
const view = params.get("view");

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      {view === "nudge" ? (
        <NudgePopupView />
      ) : view === "notify" ? (
        <NotifyPopupView />
      ) : (
        <App />
      )}
    </StrictMode>,
  );
}
