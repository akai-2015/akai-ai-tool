import { createContext, useContext } from "react";
import type { EnvReport, ModelFile, ModelInfo, Settings, Tick } from "./api";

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

/** 从概览/推荐卡跳到模型页的「下载意图」：把仓库、来源、量化一起带过去 */
export type DlIntent = { repo: string; src: "hf" | "ms"; quant?: string; auto?: boolean; t: number };

export interface AppCtxValue {
  env: EnvReport | null;
  settings: Settings | null;
  tick: Tick | null;
  save: (s: Settings) => Promise<void>;
  refresh: () => Promise<void>;
  goto: (p: PageId) => void;
  focusModel: string;
  setFocusModel: (id: string) => void;
  dlIntent: DlIntent | null;
  goDownload: (r: Omit<DlIntent, "t">) => void;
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
  dlIntent: null,
  goDownload: () => {},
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

/** 选一个默认对话模型：和对话页/Agent 用同一套「最优」打分，保证各处默认一致 */
export const pickDefaultModel = (models: ModelFile[], vramMB: number) =>
  rankModels(models, vramMB)[0]?.path ?? "";

/** 草稿 / 投影文件：不能单独加载，也不该出现在任何模型选择里 */
export const SPECIAL_MODEL = /dspark|dflash|draft|eagle|mtp|mmproj|projector/i;

/** 打分和排序只要能拿到这些字段就行：router 的 ModelInfo 和本机扫描的 ModelFile 都能用 */
type ScoreInput = {
  path?: string;
  id?: string;
  kind?: string;
  size_mb?: number;
  quant?: string;
  n_params?: number;
  n_ctx_train?: number;
};

/**
 * 「最优模型」打分：对话页、Agent、定时、启动设置默认都选它，排序也按它从高到低。
 * 原则：能对话的优先（文本 > 多模态 > 生成类），能塞进显存的优先，参数大的优先，量化高的优先。
 */
export const modelScore = (m: ScoreInput, vramMB: number) => {
  if (SPECIAL_MODEL.test(m.path || m.id || "")) return -1000;
  let s = 0;
  const k = m.kind || "";
  if (k.includes("文本")) s += 100;
  else if (k.includes("多模态") || k.includes("视觉")) s += 80;
  else if (k.includes("嵌入") || k.includes("向量") || k.includes("重排") || k.toLowerCase().includes("embed"))
    s -= 60;
  else if (k.includes("图像生成") || k.includes("视频生成")) s -= 200;

  // 光看 kind 不够：TTS / OCR / 嵌入这些小专用模型经常被识别成「文本」，
  // 名字再兜一层，别让 0.3 GB 的语音模型抢走默认模型的位置
  const nm = `${m.path || ""} ${m.id || ""}`.toLowerCase();
  if (/(whisper|vieneu|tts|audio|speech|sensevoice|paraformer|vocoder|asr)/.test(nm)) s -= 120;
  if (/(embed|(^|[^a-z])bge|gte[-_]|rerank|vector)/.test(nm)) s -= 80;
  if (/ocr/i.test(nm)) s -= 30;
  // 翻译专用小模型（Hy-MT2 之类）干活很专一，不适合当通用默认模型
  if (/translat|hy[-_]?mt|[-_]mt\d/i.test(nm)) s -= 50;
  if (/(i2v|t2v|wan2|ref2va|fl2va|i2va|minimax_h3|hyperflow|qwen[-_]image|z[-_]?image|flux|umt5)/.test(nm)) s -= 90;

  const gb = (m.size_mb || 0) / 1024;
  const budget = vramMB > 0 ? (vramMB / 1024) * 0.85 : 0;
  if (budget > 0) s += gb > 0 && gb <= budget ? 25 : -30;

  // 能力看参数量：拿不到 n_params 就按体积估（体积是唯一还能反映「多大」的线索）。
  // 0.3 GB 的专用小模型不能因为「量化高」就排到 27B 前面，所以体积这一项要占分量。
  const params = (m.n_params || 0) / 1e9;
  s += params > 0 ? Math.min(45, params * 1.5) : Math.min(40, gb * 2.2);

  const q = (m.quant || "").toUpperCase();
  if (q.includes("BF16") || q.includes("F16")) s += 6;
  else if (q.includes("Q8")) s += 5;
  else if (q.includes("Q6")) s += 4;
  else if (q.includes("Q5")) s += 3;
  else if (q.includes("Q4")) s += 2;
  else if (q.includes("Q3")) s += 1;

  s += Math.min(6, (m.n_ctx_train || 0) / 65536);
  return s;
};

const modelKey = (m: ScoreInput) => m.id || m.path || "";

/** 按「最优」从高到低排：第一个就是默认该用的那个 */
export const rankModels = <T extends ScoreInput>(models: T[], vramMB: number) =>
  models
    .slice()
    .sort((a, b) => modelScore(b, vramMB) - modelScore(a, vramMB) || modelKey(a).localeCompare(modelKey(b)));

/** 最优模型（没有可用显卡信息时按体积/量化挑） */
export const bestModel = <T extends ScoreInput>(models: T[], vramMB: number): T | undefined =>
  rankModels(models, vramMB)[0];

const baseName = (s?: string) =>
  (s || "")
    .replace(/[\\/]/g, "/")
    .split("/")
    .pop()!
    .replace(/\.gguf$/i, "")
    .toLowerCase();

/**
 * 「只加载」白名单过滤：设置里限定了只加载某个模型时，
 * 其他模型不该出现在任何选择框里（选得到却加载不了最误导人）。
 */
export const allowedModels = <T extends ScoreInput>(models: T[], only: string[] | undefined): T[] => {
  if (!only || only.length === 0) return models;
  const wants = only.map(baseName).filter(Boolean);
  return models.filter((m) => wants.includes(baseName(m.path || m.id)));
};
