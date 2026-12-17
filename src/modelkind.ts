/** 全站统一的模型用途分类：模型页筛选、运行页筛选、下载搜索筛选都用这一套 */
export const MODEL_FILTERS = [
  "全部",
  "文本",
  "多模态",
  "编程",
  "推理",
  "向量",
  "语音",
  "重排",
  "图像",
  "视频",
] as const;

export type ModelFilter = (typeof MODEL_FILTERS)[number];

const CODER = /(^|[^a-z])(coder|code|sql|starcoder|codeqwen|codegen|codestral)/i;
const REASON = /(^|[-_/])r1|reason|think|math|qwq|distill/i;
const EMBED = /embed|bge|gte[-_]|e5[-_]|m3e|vector|nomic|jina|sentence[-_]?transformers/i;
const RERANK = /rerank/i;
const AUDIO =
  /whisper|tts|audio|speech|sensevoice|paraformer|vocoder|asr|parakeet|kokoro|vieneu/i;
const VLM =
  /(^|[-_/])(vl|vision)|qwen[\d.]*vl|llava|minicpm-v|internvl|pixtral|omni|multimodal|(^|[-_/])ocr|ocr[-_]/i;
const VIDEO = /i2v|t2v|wan2|wanx|hunyuanvideo|ltx-video|lipsync|svd_|cosmos|ref2va|fl2va|i2va|minimax_h3|hyperflow/i;
const IMAGE =
  /flux|sdxl|sd3|stable-diffusion|qwen-image|qwen_image|kolors|pixart|diffus|z[_-]?image/i;

/** 给远端仓库（HF / 魔搭）按名字猜用途 */
export function repoKind(id: string): string {
  const h = id.toLowerCase();
  if (RERANK.test(h)) return "重排";
  if (EMBED.test(h)) return "向量";
  if (AUDIO.test(h)) return "语音";
  if (VLM.test(h)) return "多模态";
  if (VIDEO.test(h)) return "视频";
  if (IMAGE.test(h)) return "图像";
  if (CODER.test(h)) return "编程";
  if (REASON.test(h)) return "推理";
  return "文本";
}

/** 本地模型（kind 来自后端识别）是否属于某个筛选；编程 / 推理优先按名字细分 */
export function modelMatches(kind: string, name: string, f: string): boolean {
  const s = `${name} ${kind}`;
  if (f === "全部") return true;
  // 草稿 / 投影文件不能单独用，只在「全部」里出现，别混进多模态误导人
  if (kind === "草稿模型" || kind === "视觉投影") return false;
  if (f === "编程") return CODER.test(s);
  if (f === "推理") return REASON.test(s);
  if (f === "文本") return kind === "文本" && !CODER.test(s) && !REASON.test(s);
  if (f === "多模态") return kind.includes("多模态") || kind.includes("视觉");
  if (f === "向量") return kind.includes("嵌入") || kind.includes("向量");
  if (f === "视频") return kind.includes("视频");
  if (f === "图像") return kind.includes("图像");
  return kind.includes(f);
}

/** 点某个用途且当前结果为空时，自动用这个词补搜一批 */
export const keywordOf: Record<string, string> = {
  文本: "instruct gguf",
  多模态: "vision gguf",
  编程: "coder gguf",
  推理: "reasoning gguf",
  向量: "embedding gguf",
  语音: "whisper gguf",
  重排: "rerank gguf",
  图像: "flux gguf",
  视频: "wan gguf",
};

/** 推荐 tab 每个用途拿哪些词去 HF / 魔搭搜 */
export const REC_QUERIES: Record<string, string[]> = {
  适合我的电脑: ["qwen3-8b gguf", "qwen3-4b gguf", "gemma3-4b gguf", "qwen2.5-7b gguf"],
  全部: ["qwen3-8b gguf", "gemma3-4b gguf", "qwen2.5-7b gguf", "qwen3-4b gguf"],
  文本: ["qwen3-8b gguf", "qwen2.5-7b gguf", "gemma3-4b gguf"],
  多模态: ["qwen2.5-vl-7b gguf", "qwen3-vl-8b gguf", "minicpm-v gguf"],
  编程: ["qwen2.5-coder-7b gguf", "qwen2.5-coder-3b gguf", "deepseek-coder-6.7b gguf"],
  推理: ["deepseek-r1-distill-7b gguf", "qwen3-8b gguf", "r1-distill-qwen-7b gguf"],
  向量: ["bge-m3 gguf", "embeddinggemma gguf", "bge-small gguf"],
  语音: ["whisper gguf", "sensevoice gguf", "tts gguf"],
  重排: ["bge-reranker gguf", "rerank gguf"],
  图像: ["flux gguf", "qwen-image gguf", "stable-diffusion gguf"],
  视频: ["wan2.2-ti2v-5b gguf", "wan2.1 gguf", "i2v gguf"],
};
