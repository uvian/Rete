import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";

const App = lazy(() => import("./App"));
const NotifyPopupView = lazy(() =>
  import("./components/NotifyPopupView").then((m) => ({
    default: m.NotifyPopupView,
  })),
);
const NudgePopupView = lazy(() =>
  import("./components/NudgePopupView").then((m) => ({
    default: m.NudgePopupView,
  })),
);

const params = new URLSearchParams(window.location.search);
const view = params.get("view");

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <Suspense fallback={null}>
        {view === "nudge" ? (
          <NudgePopupView />
        ) : view === "notify" ? (
          <NotifyPopupView />
        ) : (
          <App />
        )}
      </Suspense>
    </StrictMode>,
  );
}
