import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App";
import { NudgePopupView } from "./components/NudgePopupView";

const params = new URLSearchParams(window.location.search);
const isNudgeView = params.get("view") === "nudge";

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>{isNudgeView ? <NudgePopupView /> : <App />}</StrictMode>,
  );
}
