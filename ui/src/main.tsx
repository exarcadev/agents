import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./exarca-kit/kit.css";
import "./styles.css";
import { applyZoom } from "./zoom";
import { applyIcon, applyLook, applyTextSize, loadIcon, loadLook, loadTextSize } from "./components/Appearance";

// The look is saved on this Mac; apply it before the first paint.
applyLook(loadLook());
applyTextSize(loadTextSize());
applyZoom();
applyIcon(loadIcon());

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
