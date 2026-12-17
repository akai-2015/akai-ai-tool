/** 下载记录：只落在本机 localStorage（locmodel.dlhistory），不动后端配置 */

export interface DlRecord {
  key: string;
  /** 仓库 id，例如 unsloth/Qwen3-8B-GGUF */
  repo: string;
  /** 仓库内文件路径，用于重新下载 */
  file: string;
  /** 文件名（basename），用于列表展示 */
  name: string;
  sizeMb: number;
  src: "hf" | "ms";
  /** 落盘的本地完整路径 */
  path: string;
  at: number;
}

const KEY = "locmodel.dlhistory";
const MAX = 200;

export const readHistory = (): DlRecord[] => {
  try {
    const raw = localStorage.getItem(KEY);
    const arr = raw ? JSON.parse(raw) : [];
    return Array.isArray(arr) ? (arr as DlRecord[]).filter((x) => x && x.path && x.name) : [];
  } catch {
    return [];
  }
};

const save = (list: DlRecord[]) => {
  try {
    localStorage.setItem(KEY, JSON.stringify(list.slice(0, MAX)));
  } catch {
    /* 隐私模式写不进去就算了，不影响下载 */
  }
  return list.slice(0, MAX);
};

/** 同路径只留最新一条，新的排最前 */
export const pushHistory = (r: DlRecord): DlRecord[] => {
  const list = readHistory().filter((x) => x.path.toLowerCase() !== r.path.toLowerCase());
  list.unshift(r);
  return save(list);
};

export const dropHistory = (path: string): DlRecord[] =>
  save(readHistory().filter((x) => x.path.toLowerCase() !== path.toLowerCase()));

export const clearHistory = (): DlRecord[] => {
  try {
    localStorage.removeItem(KEY);
  } catch {
    /* ignore */
  }
  return [];
};

const pad = (n: number) => String(n).padStart(2, "0");

/** 今天 14:03 / 昨天 09:20 / 12-14 08:31 */
export const fmtWhen = (t: number) => {
  const d = new Date(t);
  const now = new Date();
  const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const sameDay = (a: Date, b: Date) =>
    a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
  if (sameDay(d, now)) return `今天 ${hm}`;
  const y = new Date(now.getTime() - 86400000);
  if (sameDay(d, y)) return `昨天 ${hm}`;
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${hm}`;
};

export const dirOf = (p: string) => p.replace(/[\\/][^\\/]+$/, "");
