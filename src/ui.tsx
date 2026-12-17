import React from "react";

export const toast = (msg: string) => {
  const el = document.getElementById("toast");
  if (!el) return;
  el.textContent = msg;
  el.classList.add("on");
  window.clearTimeout((toast as any)._t);
  (toast as any)._t = window.setTimeout(() => el.classList.remove("on"), 2200);
};

/** 窗口不可见（最小化/切走）时自动跳过的轮询，返回取消函数 */
export const poll = (fn: () => void, ms: number) => {
  const id = window.setInterval(() => {
    if (document.visibilityState === "visible") fn();
  }, ms);
  return () => window.clearInterval(id);
};

export const Icon = ({ d, size = 17 }: { d: string; size?: number }) => (
  <svg
    viewBox="0 0 24 24"
    width={size}
    height={size}
    fill="none"
    stroke="currentColor"
    strokeWidth={1.7}
    strokeLinecap="round"
    strokeLinejoin="round"
    style={{ flex: "0 0 auto" }}
  >
    <path d={d} />
  </svg>
);

export const I = {
  overview: "M4 13h6V4H4v9zm0 7h6v-4H4v4zm10 0h6v-9h-6v9zm0-16v4h6V4h-6z",
  models: "M12 3l8 4.5v9L12 21l-8-4.5v-9L12 3zm0 0v18M4 7.5l8 4.5 8-4.5",
  run: "M7 4l13 8-13 8V4z",
  chat: "M4 5h16v11H9l-5 4V5z",
  agent: "M12 3a4 4 0 014 4v1h2a2 2 0 012 2v8a2 2 0 01-2 2H6a2 2 0 01-2-2V10a2 2 0 012-2h2V7a4 4 0 014-4zm-2 10v2m4-2v2",
  schedule: "M4 6h16v14H4V6zm0 5h16M8 3v5m8-5v5",
  image: "M4 5h16v14H4V5zm3 8l3.5-3.5L15 14l2-2 3 3M8.5 9.5h.01",
  video: "M4 6h11v12H4V6zm11 4l5-3v10l-5-3v-4z",
  monitor: "M4 5h16v11H4V5zm5 15h6m-3-4v4",
  settings:
    "M12 9a3 3 0 100 6 3 3 0 000-6zm8.4 3a8.4 8.4 0 00-.1-1.2l2-1.6-2-3.4-2.4 1a8.4 8.4 0 00-2-1.2L15.5 3h-3.9l-.4 2.6c-.7.3-1.4.7-2 1.2l-2.4-1-2 3.4 2 1.6a8.4 8.4 0 000 2.4l-2 1.6 2 3.4 2.4-1c.6.5 1.3.9 2 1.2l.4 2.6h3.9l.4-2.6c.7-.3 1.4-.7 2-1.2l2.4 1 2-3.4-2-1.6c.1-.4.1-.8.1-1.2z",
  expand: "M4 9V4h5M20 15v5h-5M20 9V4h-5M4 15v5h5",
  collapse: "M8 4v5H4m12 0V4h4M8 20v-5H4m12 5v-5h4",
  refresh: "M20 12a8 8 0 11-2.3-5.7M20 4v4h-4",
  folder: "M3 6h7l2 2h9v11H3V6z",
  download: "M12 4v11m0 0l-4-4m4 4l4-4M4 20h16",
  trash: "M4 7h16M9 7V4h6v3m-8 0l1 13h8l1-13",
  plus: "M12 5v14M5 12h14",
  check: "M4 12l5 5L20 6",
  send: "M4 12l16-8-6 16-2.5-6L4 12z",
  star: "M12 4l2.4 5 5.6.8-4 4 1 5.6-5-2.7-5 2.7 1-5.6-4-4 5.6-.8L12 4z",
  more: "M6 12h.01M12 12h.01M18 12h.01",
  x: "M6 6l12 12M18 6L6 18",
  play: "M8 5l11 7-11 7V5z",
  stop: "M6 6h12v12H6z",
  procs: "M5 20V10m7 10V4m7 16v-6",
  spark: "M13 2L4 14h6l-1 8 9-12h-6l1-8z",
  chevron: "M9 6l6 6-6 6",
  back: "M15 6l-6 6 6 6",
  shield: "M12 3l8 3v6c0 5-4 8-8 9-4-1-8-4-8-9V6l8-3z",
  file: "M7 3h7l5 5v13H7V3zm7 0v5h5",
  chip: "M9 9h6v6H9V9zM4 9h2m-2 6h2m12-6h2m-2 6h2M9 4v2m6-2v2M9 18v2m6-2v2",
  log: "M6 4h12v16H6V4zm3 4h6m-6 4h6m-6 4h4",
};
