// 模型吐字速度：实测结果本地缓存，一处测完全站可见
const KEY = "locmodel.tps.v1";

type Rec = { tps: number; at: number };

const read = (): Record<string, Rec> => {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) || "{}");
    return v && typeof v === "object" ? v : {};
  } catch {
    return {};
  }
};

/** 同一个模型可能用「完整路径」或「文件 id」两种键存下来，这里都认 */
const baseName = (k: string) => (k.replace(/\\/g, "/").split("/").pop() || "").replace(/\.gguf$/i, "").toLowerCase();

export const getTps = (model: string): number => {
  if (!model) return 0;
  const all = read();
  const r = all[model];
  if (r && Number.isFinite(r.tps)) return r.tps;
  const want = baseName(model);
  const hit = Object.keys(all).find((k) => baseName(k) === want);
  return hit && Number.isFinite(all[hit].tps) ? all[hit].tps : 0;
};

export const putTps = (model: string, tps: number) => {
  const all = read();
  all[model] = { tps, at: Date.now() };
  try {
    localStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    /* 存储满了就算了 */
  }
};

export const tpsLevel = (tps: number) => (tps >= 30 ? "fast" : tps >= 12 ? "ok" : "slow");

/** 让模型先输出一段话，按 usage.completion_tokens / 耗时 算真实 tok/s */
export const bench = async (model: string, port: number, maxTokens = 64): Promise<number> => {
  const t0 = performance.now();
  const res = await fetch(`http://127.0.0.1:${port}/v1/chat/completions`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      model,
      stream: false,
      max_tokens: maxTokens,
      temperature: 0.3,
      messages: [{ role: "user", content: "用一句话介绍你自己，然后随便聊两句今天适合做什么。" }],
    }),
  });
  if (!res.ok) throw new Error(`服务返回 ${res.status}`);
  const j = await res.json();
  const ms = performance.now() - t0;
  const out: number = j?.usage?.completion_tokens ?? 0;
  if (!out || ms <= 0) throw new Error("没有拿到输出 token 数，换个模型试试");
  return (out / ms) * 1000;
};
