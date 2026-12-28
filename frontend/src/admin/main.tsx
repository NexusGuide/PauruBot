import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@shared/styles.css";
import "./theme.css";
import "./panel.css";
import { applyTheme, savedTheme } from "./theme";
import { App } from "./App";

applyTheme(savedTheme());
try {
  if (localStorage.getItem("admin.motion") === "off") document.documentElement.dataset.motion = "off";
} catch { /* Browser storage is optional. */ }

// One pointer effect for shared controls, custom screens and portalled sheets.
document.addEventListener("pointerdown", (event) => {
  if (!event.isPrimary || event.button !== 0 || !(event.target instanceof Element)) return;
  if (document.documentElement.dataset.motion === "off" || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const control = event.target.closest<HTMLElement>("button:not(:disabled), a[href]");
  if (!control || !control.animate) return;
  const box = control.getBoundingClientRect();
  const pulse = document.createElement("span");
  pulse.className = "pu-pulse";
  const x = event.clientX - box.left;
  const y = event.clientY - box.top;
  const size = Math.min(140, Math.max(box.width, box.height));
  Object.assign(pulse.style, {
    left: box.left + "px", top: box.top + "px", width: box.width + "px", height: box.height + "px",
    borderRadius: getComputedStyle(control).borderRadius,
    background: `radial-gradient(circle ${size}px at ${x}px ${y}px, currentColor, transparent)`,
    color: getComputedStyle(control).color,
  });
  document.body.appendChild(pulse);
  const effect = pulse.animate([{ opacity: 0.18 }, { opacity: 0 }], { duration: 280, easing: "ease-out" });
  effect.onfinish = effect.oncancel = () => pulse.remove();
});

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

if ("serviceWorker" in navigator && (location.protocol === "https:" || location.hostname === "localhost")) {
  window.addEventListener("load", () => {
    navigator.serviceWorker.register("/admin/sw.js", { scope: "/admin/" }).catch(() => undefined);
  });
}
