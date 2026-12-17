import { createContext, useContext } from "react";
import type { EnvReport, ModelFile, Settings, Tick } from "./api";

export type PageId =
  | "overview"
  | "models"
  | "run"
  | "chat"
  | "agent"
  | "schedule"
  | "procs"
  | "monitor"
  | "logs"
  | "settings";

export interface AppCtxValue {
  env: EnvReport | null;
  settings: Settings | null;
  tick: Tick | null;
  save: (s: Settings) => Promise<void>;
  refresh: () => Promise<void>;
  goto: (p: PageId) => void;
  focusModel: string;
  setFocusModel: (id: string) => void;
}

export const AppCtx = createContext<AppCtxValue>({
  env: null,
  settings: null,
  tick: null,
  save: async () => {},
  refresh: async () => {},
  goto: () => {},
  focusModel: "",
  setFocusModel: () => {},
});

export const useApp = () => useContext(AppCtx);

export const GB = (mb: number) => mb / 1024;
export const num = (v: number, d = 1) => (Number.isFinite(v) ? v.toFixed(d) : "--");

/** 按显存估算"流畅运行 N B 以内" */
export const fitBounds = (vramMB: number) => {
  const v = GB(vramMB);
  if (!v) return { base: 7, moe: 32 };
  const base = Math.max(1, Math.round((v * 0.85) / 1.02));
  const moe = Math.round(base * 4);
  return { base, moe };
};

export const fmtSize = (mb: number) => (mb >= 1024 ? `${(mb / 1024).toFixed(1)} GB` : `${Math.round(mb)} MB`);

/** 选一个默认对话模型：优先文本/多模态，能在显存里跑下的最大的那个 */
export const pickDefaultModel = (models: ModelFile[], vramMB: number) => {
  const text = models.filter((m) => m.kind.includes("文本") || m.kind.includes("视觉") || m.kind.includes("多模态"));
  const pool = text.length ? text : models;
  const limit = (vramMB / 1024) * 0.88;
  const fits = pool.filter((m) => m.size_mb / 1024 <= limit);
  const list = (fits.length ? fits : pool).slice().sort((a, b) => b.size_mb - a.size_mb);
  return list[0]?.path ?? models[0]?.path ?? "";
};
