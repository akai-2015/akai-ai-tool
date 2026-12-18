import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface ModelOverride {
  alias: string;
  ctx: number;
  gpu_layers: number;
  extra: string;
}

export interface Settings {
  llama_server_path: string;
  models_dir: string;
  gguf_dirs: string[];
  ollama_url: string;
  service_port: number;
  router_port: number;
  max_loaded: number;
  default_ctx: number;
  default_parallel: number;
  default_threads: number;
  gpu_layers: number;
  auto_start_service: boolean;
  auto_start_ollama: boolean;
  preload_model: string;
  hf_endpoint: string;
  allow_lan: boolean;
  /** 对外接口的 API 密钥；空 = 不校验 */
  api_key: string;
  /** 本机（127.0.0.1）调用是否免密钥 */
  api_key_local_free: boolean;
  /** 只允许加载的模型（id 或路径）；空数组 = 不限制 */
  only_load: string[];
  /** 预设加载：启动后自动驻留这些模型 */
  preload_models: string[];
  model_dir: string;
  theme: string;
  update_feed: string;
  update_repo: string;
  overrides: Record<string, ModelOverride>;
}

export interface GpuInfo {
  name: string;
  vram_total: number;
  vram_used: number;
  util: number;
  temp: number;
  power: number;
  power_limit: number;
  available: boolean;
}

export interface MemInfo {
  total_mb: number;
  used_mb: number;
  avail_mb: number;
  pct: number;
}

export interface CpuInfo {
  name: string;
  cores: number;
  threads: number;
  pct: number;
}

export interface DiskInfo {
  drive: string;
  total_gb: number;
  free_gb: number;
  ssd: boolean;
}

export interface ModelInfo {
  id: string;
  display: string;
  status: string;
  kind: string;
  size_mb: number;
  n_params: number;
  ftype: string;
  quant: string;
  n_ctx_train: number;
  ctx: number;
  path: string;
  child_port: number | null;
  vram_mb: number;
  vram_est: boolean;
  tps: number;
  tokens_total: number;
}

export interface ModelFile {
  path: string;
  name: string;
  file_name: string;
  size_mb: number;
  quant: string;
  kind: string;
  dir: string;
  mmproj: string | null;
}

export interface RecModel {
  name: string;
  repo: string;
  kind: string;
  params_b: number;
  quant: string;
  vram_gb: number;
  est_tps: number;
  fit: string;
  downloads?: number;
  updated?: string;
  source?: string;
}

export interface ReleaseResult {
  unloaded: string[];
  ollama_stopped: string[];
  vram_before_mb: number;
  vram_after_mb: number;
  freed_mb: number;
}

export interface OllamaModel {
  name: string;
  size: string;
  family: string;
  params: string;
  quant: string;
}

export interface EnvReport {
  llama_server: string | null;
  llama_build: string;
  models_dir: string;
  gguf_dirs: string[];
  models: ModelFile[];
  ollama_running: boolean;
  ollama_version: string;
  ollama_models: OllamaModel[];
  ollama_exe: string | null;
  gpu: GpuInfo;
  memory: MemInfo;
  cpu: CpuInfo;
  disk: DiskInfo;
  service_running: boolean;
  service_port: number;
  router_port: number;
  app_version: string;
}

export interface HfRepo {
  id: string;
  downloads: number;
  likes: number;
  updated: string;
}

export interface HfFile {
  path: string;
  size: number;
  quant: string;
  gb: number;
  verdict: string;
  vram_need: number;
}

export interface DownloadEvt {
  key: string;
  /** 后端下发的中文状态：连接中 / 续传中 / 下载中 / 已暂停 / 完成 / 失败 */
  status: string;
  done: number;
  total: number;
  pct: number;
  speed: number;
  path: string;
  msg: string;
}

/** 下载状态判定（后端用中文状态词，这里统一收口，避免页面各写一套） */
export const dlBusy = (s: string) => s === "下载中" || s === "连接中" || s === "续传中";
export const dlPaused = (s: string) => s === "已暂停";
export const dlDone = (s: string) => s === "完成";
export const dlFailed = (s: string) => s === "失败";

export interface UpdateInfo {
  llama_current: string;
  llama_build: number;
  llama_latest: string;
  llama_build_latest: number;
  llama_has_update: boolean;
  llama_date: string;
  app_current: string;
  app_latest: string;
  app_has_update: boolean;
  app_url: string;
  notes: string;
  error: string;
  checked_at: number;
}

export interface TickModel {
  id: string;
  status: string;
  tps: number;
}

export interface Tick {
  gpu: GpuInfo;
  mem: MemInfo;
  cpu: CpuInfo;
  disk: DiskInfo;
  service: { running: boolean; port: number | null };
  models: TickModel[];
  tps_total?: number;
}

export interface FsEntry {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  ext: string;
}

export interface ShellResult {
  code: number;
  stdout: string;
  stderr: string;
  ms: number;
}

export interface ProcInfo {
  pid: number;
  name: string;
  exe: string;
  cpu: number;
  mem_mb: number;
  gpu_mb: number;
  kind: string;
}

export const api = {
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  envReport: () => invoke<EnvReport>("env_report"),

  serviceStart: () => invoke<number>("service_start"),
  serviceStop: () => invoke<void>("service_stop"),
  serviceRestart: () => invoke<number>("service_restart"),
  serviceState: () => invoke<{ running: boolean; port: number | null }>("service_state"),
  serviceLog: (lines = 300) => invoke<string>("service_log", { lines }),

  listModels: () => invoke<ModelInfo[]>("list_models"),
  loadModel: (id: string) => invoke<string>("load_model", { id }),
  unloadModel: (id: string) => invoke<void>("unload_model", { id }),
  modelParams: (id: string) =>
    invoke<{ alias: string; ctx: number; gpu_layers: number; extra: string; default_ctx: number; default_gpu_layers: number }>(
      "model_params",
      { id }
    ),
  saveModelParams: (p: { id: string; alias: string; ctx: number; gpu_layers: number; extra: string; restart: boolean }) =>
    invoke<void>("save_model_params", {
      id: p.id,
      alias: p.alias,
      ctx: p.ctx,
      // Tauri 2 的命令参数按 camelCase 传，写成 gpu_layers 会报 missing required key
      gpuLayers: p.gpu_layers,
      extra: p.extra,
      restart: p.restart,
    }),

  /** 启动设置：上下文、加载方式、思考模式、Flash Attention、KV 缓存、高级参数 */
  launchParams: (id: string) =>
    invoke<{
      ctx: number;
      ctx_override: number;
      load_mode: string;
      flash_attn: string;
      kv_type: string;
      think: string;
      extra: string;
      default_ctx: number;
      default_parallel: number;
    }>("model_params", { id }),
  saveLaunch: (p: {
    id: string;
    ctx: number;
    load_mode: string;
    flash_attn: string;
    kv_type: string;
    think: string;
    extra: string;
    restart: boolean;
  }) => invoke<void>("save_launch", {
    id: p.id,
    ctx: p.ctx,
    // 多词参数必须 camelCase，否则后端报 missing required key loadMode
    loadMode: p.load_mode,
    flashAttn: p.flash_attn,
    kvType: p.kv_type,
    think: p.think,
    extra: p.extra,
    restart: p.restart,
  }),

  gatewayStart: (port: number) => invoke<number>("gateway_start", { port }),
  gatewayStop: () => invoke<void>("gateway_stop"),
  gatewayState: () => invoke<{ running: boolean; port: number }>("gateway_state"),

  hfSearch: (q: string) => invoke<HfRepo[]>("hf_search", { q }),
  hfFiles: (repo: string) => invoke<HfFile[]>("hf_files", { repo }),
  msSearch: (q: string) => invoke<HfRepo[]>("ms_search", { q }),
  msFiles: (repo: string) => invoke<HfFile[]>("ms_files", { repo }),
  hfDownload: (repo: string, file: string, source: "hf" | "ms" = "hf") =>
    invoke<string>("hf_download", { repo, file, source }),
  cancelDownload: (key: string) => invoke<void>("download_cancel", { key }),
  scanModels: () => invoke<ModelFile[]>("scan_models_now"),
  ensureOllama: () => invoke<string>("ensure_ollama"),
  releaseResources: () => invoke<ReleaseResult>("release_resources"),
  recommendModels: () => invoke<RecModel[]>("recommend_models"),
  testChat: (model: string, prompt: string) => invoke<string>("test_chat", { model, prompt }),

  checkUpdates: () => invoke<UpdateInfo>("check_updates"),
  updateLlama: () => invoke<string>("update_llama"),
  downloadAppUpdate: (url: string) => invoke<string>("download_app_update", { url }),
  installAppUpdate: (path: string) => invoke<void>("install_app_update", { path }),
  openPath: (path: string) => invoke<void>("open_path", { path }),

  fsHome: () => invoke<string>("fs_home"),
  fsList: (path: string) => invoke<FsEntry[]>("fs_list", { path }),
  fsRead: (path: string, max?: number) => invoke<string>("fs_read", { path, max }),
  fsWrite: (path: string, content: string) => invoke<number>("fs_write", { path, content }),
  fsMkdir: (path: string) => invoke<void>("fs_mkdir", { path }),
  fsOpen: (path: string) => invoke<void>("fs_open", { path }),
  pathExists: (path: string) => invoke<boolean>("path_exists", { path }),
  ggufPeek: (path: string) => invoke<ModelFile>("gguf_peek", { path }),
  deleteModelFile: (path: string) => invoke<number>("delete_model_file", { path }),
  shellRun: (cwd: string, cmd: string, timeout_sec?: number) =>
    invoke<ShellResult>("shell_run", { cwd, cmd, timeoutSec: timeout_sec }),
  saveB64: (dir: string, name: string, data: string) => invoke<string>("save_b64", { dir, name, data }),
  readB64: (path: string) => invoke<string>("read_b64", { path }),

  procsList: () => invoke<ProcInfo[]>("procs_list"),
  procKill: (pid: number) => invoke<void>("proc_kill", { pid }),
  netInfo: () => invoke<{ allow_lan: boolean; lan_ip: string; port: number }>("net_info"),
  setAllowLan: (on: boolean) => invoke<{ allow_lan: boolean; port: number; lan_ip: string }>("set_allow_lan", { on }),
  setMaxLoaded: (n: number) => invoke<{ running: boolean; port: number | null; max: number }>("set_max_loaded", { n }),
  genApiKey: () => invoke<string>("gen_api_key"),

  opLog: (kind: string, msg: string) => invoke<void>("op_log", { kind, msg }),
  opLogRead: (lines = 400) => invoke<string>("op_log_read", { lines }),
  opLogPath: () => invoke<string>("op_log_path"),
  opLogClear: () => invoke<void>("op_log_clear"),
};

/** 记一条操作日志：失败也不打断业务 */
export const logOp = (kind: string, msg: string) => {
  api.opLog(kind, msg).catch(() => {});
};

export interface OpEntry {
  at: string;
  kind: string;
  text: string;
  raw: string;
}

/** 把 ops.log 的文本切成结构化行 */
export const parseOps = (raw: string): OpEntry[] =>
  raw
    .split("\n")
    .map((l) => l.trimEnd())
    .filter(Boolean)
    .map((l) => {
      const m = l.match(/^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})\s+\[(.+?)\]\s?(.*)$/);
      if (!m) return { at: "", kind: "", text: l, raw: l };
      return { at: m[1], kind: m[2], text: m[3], raw: l };
    });

export const events = {
  onTick: (cb: (p: Tick) => void) => listen<Tick>("tick", (e) => cb(e.payload)),
  onDownload: (cb: (p: DownloadEvt) => void) => listen<DownloadEvt>("download", (e) => cb(e.payload)),
  onGateway: (cb: (p: { running: boolean; port: number }) => void) =>
    listen<{ running: boolean; port: number }>("gateway", (e) => cb(e.payload)),
  onService: (cb: (p: { running: boolean; port: number | null }) => void) =>
    listen<{ running: boolean; port: number | null }>("service", (e) => cb(e.payload)),
  onUpdate: (cb: (p: { pct: number; done: number; total: number }) => void) =>
    listen<{ pct: number; done: number; total: number }>("update", (e) => cb(e.payload)),
};

export const fmtBytes = (b: number) => {
  if (!b) return "0 B";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  let n = b;
  while (n >= 1024 && i < u.length - 1) {
    n /= 1024;
    i++;
  }
  return `${n.toFixed(n < 10 && i > 1 ? 2 : 0)} ${u[i]}`;
};

export const gb = (mb: number) => `${(mb / 1024).toFixed(1)} GB`;
export const params = (n: number) => (n ? `${(n / 1e9).toFixed(1)}B` : "--");
export const speed = (bps: number) => `${(bps / 1024 / 1024).toFixed(1)} MB/s`;

