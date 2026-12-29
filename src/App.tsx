import { lazy, Suspense, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./App.css";
import WidgetView from "./WidgetView";

// Settings is most of the UI code; loading it lazily keeps the always-on
// widget window's bundle small.
const SettingsView = lazy(() => import("./SettingsView"));
const PopupView = lazy(() => import("./PopupView"));
const ToastView = lazy(() => import("./ToastView"));
const PrompterView = lazy(() => import("./PrompterView"));

function App() {
  const label = getCurrentWindow().label;
  useEffect(() => {
    invoke("ui_ready").catch((err) => console.error("ui_ready failed:", err));
  }, []);
  if (label === "toast") {
    return (
      <Suspense fallback={null}>
        <ToastView />
      </Suspense>
    );
  }
  if (label === "prompter") {
    return (
      <Suspense fallback={null}>
        <PrompterView />
      </Suspense>
    );
  }
  if (label === "popup") {
    return (
      <Suspense fallback={null}>
        <PopupView />
      </Suspense>
    );
  }
  return label === "settings" ? (
    <Suspense fallback={null}>
      <SettingsView />
    </Suspense>
  ) : (
    <WidgetView />
  );
}

export default App;
