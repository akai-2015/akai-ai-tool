import { useEffect, useState } from "react";
import { api, type Settings as S, type UpdateInfo } from "../api";
import { useApp, rankModels, fmtSize } from "../appctx";
import { toast } from "../ui";

type Tab = "general" | "model" | "engine" | "api" | "advanced" | "about";

const UI = "locmodel.ui";
const loadUI = () => {
  try {
    return JSON.parse(localStorage.getItem(UI) || "{}");
  } catch {
    return {};
  }
};

export default function Settings() {
  const { env, settings, save, refresh } = useApp();
  const [tab, setTab] = useState<Tab>("general");
  const [draft, setDraft] = useState<S | null>(settings);
  const [ui, setUi] = useState<any>(loadUI());
  const [upd, setUpd] = useState<UpdateInfo | null>(null);
  const [checking, setChecking] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [appBusy, setAppBusy] = useState(false);
  const [newDir, setNewDir] = useState("");
  const [pickOnly, setPickOnly] = useState("");
  const [pickOnly2, setPickOnly2] = useState("");
  const [keyShown, setKeyShown] = useState(false);
  const [lanIp, setLanIp] = useState("");

  useEffect(() => setDraft(settings), [settings]);
  useEffect(() => {
    api
      .netInfo()
      .then((n) => setLanIp(n.lan_ip || ""))
      .catch(() => {});
  }, []);
  useEffect(() => {
    localStorage.setItem(UI, JSON.stringify(ui));
    document.documentElement.dataset.theme = ui.theme ?? "light";
    document.documentElement.style.fontSize = `${ui.font ?? 100}%`;
  }, [ui]);

  const set = (k: keyof S, v: any) => setDraft((d) => (d ? { ...d, [k]: v } : d));

  const persist = async () => {
    if (!draft) return;
    try {
      await save(draft);
      toast("设置已保存");
    } catch (e) {
      toast(String(e));
    }
  };

  const check = async () => {
    setChecking(true);
    try {
      const u = await api.checkUpdates();
      setUpd(u);
      if (u.error) toast(u.error);
      else if (u.llama_has_update) toast(`llama.cpp 有新版本 ${u.llama_latest}`);
      else toast("已经是最新版本");
    } catch (e) {
      toast(String(e));
    }
    setChecking(false);
  };

  const installApp = async () => {
    if (!upd?.app_url) return;
    setAppBusy(true);
    try {
      toast("开始下载安装包…");
      const p = await api.downloadAppUpdate(upd.app_url);
      toast(`下载完成，正在静默安装：${p}`);
      await api.installAppUpdate(p);
    } catch (e) {
      toast(String(e));
      setAppBusy(false);
    }
  };

  // 客户端更新：高级页与关于页共用同一组状态和按钮
  const appUpdateRow = (
    <div className="row wrap">
      <span className="tag">当前 v{env?.app_version ?? "1.1.0"}</span>
      {upd?.app_latest && <span className="tag">最新 {upd.app_latest}</span>}
      <button className="btn sm" onClick={check} disabled={checking}>
        {checking ? "检查中…" : "检查更新"}
      </button>
      <button className="btn primary sm" disabled={appBusy || !upd?.app_has_update || !upd?.app_url} onClick={installApp}>
        {appBusy ? "下载安装中…" : "下载并安装"}
      </button>
    </div>
  );

  const appUpdateStatus = upd?.app_has_update ? (
    <div className="muted">发现新版本 {upd.app_latest}：{upd.notes?.slice(0, 200) || "无更新说明"}</div>
  ) : (
    <div className="muted">
      {upd?.app_latest ? `客户端已是最新（${upd.app_latest}）` : "点「检查更新」比对 GitHub Releases 上的最新版本"}
    </div>
  );

  if (!draft) return <div className="page"><div className="empty">读取设置…</div></div>;

  return (
    <div className="page">
      <div className="page-h">
        <h1>设置</h1>
        <button className="btn primary sm" onClick={persist}>
          保存
        </button>
      </div>

      <div className="tabs">
        <button className={tab === "general" ? "on" : ""} onClick={() => setTab("general")}>
          常规
        </button>
        <button className={tab === "model" ? "on" : ""} onClick={() => setTab("model")}>
          模型与显卡
        </button>
        <button className={tab === "engine" ? "on" : ""} onClick={() => setTab("engine")}>
          推理引擎
        </button>
        <button className={tab === "api" ? "on" : ""} onClick={() => setTab("api")}>
          第三方 API
        </button>
        <button className={tab === "advanced" ? "on" : ""} onClick={() => setTab("advanced")}>
          高级
        </button>
        <button className={tab === "about" ? "on" : ""} onClick={() => setTab("about")}>
          关于
        </button>
      </div>

      {tab === "general" && (
        <div className="set-grid">
          <div className="set-block">
            <h3>界面</h3>
            <div className="set-item">
              <span className="nm">界面语言</span>
              <div className="ctrl">
                <select
                  style={{ maxWidth: 220 }}
                  value={ui.lang ?? "auto"}
                  onChange={(e) => setUi({ ...ui, lang: e.target.value })}
                >
                  <option value="auto">跟随系统</option>
                  <option value="zh-CN">简体中文</option>
                  <option value="zh-TW">繁體中文</option>
                  <option value="en">English</option>
                  <option value="ja">日本語</option>
                  <option value="ko">한국어</option>
                </select>
                <span className="muted">切换后重新加载界面</span>
              </div>
            </div>
            <div className="set-item">
              <span className="nm">外观</span>
              <div className="seg">
                {[
                  ["light", "浅色"],
                  ["dark", "深色"],
                  ["auto", "跟随系统"],
                ].map(([v, t]) => (
                  <button
                    key={v}
                    className={(ui.theme ?? "light") === v ? "on" : ""}
                    onClick={() => setUi({ ...ui, theme: v })}
                  >
                    {t}
                  </button>
                ))}
              </div>
            </div>
            <div className="set-item">
              <span className="nm">字体大小</span>
              <div className="ctrl">
                {[90, 100, 110, 125, 140].map((v) => (
                  <button
                    key={v}
                    className={`chip ${(ui.font ?? 100) === v ? "on" : ""}`}
                    onClick={() => setUi({ ...ui, font: v })}
                  >
                    {v}%
                  </button>
                ))}
              </div>
            </div>
            <div className="set-item">
              <span className="nm">回答滚动方式</span>
              <div className="ctrl">
                <select
                  style={{ maxWidth: 240 }}
                  value={ui.scroll ?? "bottom"}
                  onChange={(e) => setUi({ ...ui, scroll: e.target.value })}
                >
                  <option value="bottom">跟随到最底部</option>
                  <option value="question">停在问题开头</option>
                </select>
              </div>
            </div>
          </div>

          <div className="set-block">
            <h3>窗口</h3>
            <div className="set-item">
              <span className="nm">关闭窗口时</span>
              <div className="ctrl">
                <select
                  style={{ maxWidth: 240 }}
                  value={ui.close ?? "ask"}
                  onChange={(e) => setUi({ ...ui, close: e.target.value })}
                >
                  <option value="ask">每次询问</option>
                  <option value="tray">最小化到托盘</option>
                  <option value="quit">直接退出</option>
                </select>
              </div>
            </div>
            <div className="set-item">
              <span className="nm">最小化时也收到托盘</span>
              <div className="ctrl">
                <span className={`switch ${ui.tray ? "on" : ""}`} onClick={() => setUi({ ...ui, tray: !ui.tray })}>
                  <i />
                </span>
              </div>
            </div>
            <div className="set-item">
              <span className="nm">开机自动启动</span>
              <div className="ctrl">
                <span className={`switch ${ui.boot ? "on" : ""}`} onClick={() => setUi({ ...ui, boot: !ui.boot })}>
                  <i />
                </span>
              </div>
            </div>
          </div>
        </div>
      )}

      {tab === "model" && (
        <div className="set-grid">
          <div className="set-block">
            <h3>模型目录</h3>
            <label className="field">
              <span>模型服务目录（router 会递归扫描这里的 gguf，一个端口挂全部）</span>
              <input type="text" value={draft.models_dir} onChange={(e) => set("models_dir", e.target.value)} />
            </label>
            <div className="row">
              <input
                type="text"
                placeholder="添加额外浏览目录，回车确认"
                value={newDir}
                onChange={(e) => setNewDir(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && newDir.trim()) {
                    set("gguf_dirs", [...draft.gguf_dirs, newDir.trim()]);
                    setNewDir("");
                  }
                }}
              />
              <button
                className="btn sm"
                onClick={() => {
                  if (newDir.trim()) {
                    set("gguf_dirs", [...draft.gguf_dirs, newDir.trim()]);
                    setNewDir("");
                  }
                }}
              >
                添加
              </button>
            </div>
            <div className="row wrap">
              {draft.gguf_dirs.map((d, i) => (
                <span className="tag" key={d + i}>
                  {d}
                  <button
                    className="link"
                    style={{ marginLeft: 6 }}
                    onClick={() => set("gguf_dirs", draft.gguf_dirs.filter((_, k) => k !== i))}
                  >
                    ✕
                  </button>
                </span>
              ))}
              {draft.gguf_dirs.length === 0 && <span className="muted">没有额外目录</span>}
            </div>
            <div className="row">
              <button className="btn sm" onClick={() => api.fsOpen(draft.models_dir)}>
                打开模型目录
              </button>
              <span className="muted">
                当前 {env?.models.length ?? 0} 个模型 · 盘剩余 {env?.disk.free_gb ?? 0} GB
              </span>
            </div>
          </div>

          <div className="set-block">
            <h3>预设加载（开机驻留）</h3>
            <div className="set-item">
              <span className="nm">启动后加载</span>
              <div className="ctrl" style={{ flexDirection: "column", alignItems: "stretch", gap: 8 }}>
                <div className="row">
                  <select
                    style={{ minWidth: 260 }}
                    value={pickOnly}
                    onChange={(e) => setPickOnly(e.target.value)}
                  >
                    <option value="">选择一个模型…</option>
                    {rankModels(env?.models ?? [], env?.gpu.vram_total ?? 0)
                      .filter((m) => !(draft.preload_models ?? []).includes(m.path))
                      .map((m) => (
                        <option key={m.path} value={m.path}>
                          {m.name} · {m.kind} · {m.quant || "未知量化"} · {fmtSize(m.size_mb)}
                        </option>
                      ))}
                  </select>
                  <button
                    className="btn sm"
                    onClick={() => {
                      const list = draft.preload_models ?? [];
                      if (!pickOnly) return toast("先选一个模型");
                      const cap = Math.max(1, draft.max_loaded || 1);
                      if (list.length >= cap)
                        return toast(`最多 ${cap} 个（受「同时驻留模型数」限制，可先调大它）`);
                      set("preload_models", [...list, pickOnly]);
                      setPickOnly("");
                    }}
                  >
                    添加
                  </button>
                  {(draft.preload_models ?? []).length > 0 && (
                    <button className="btn ghost sm" onClick={() => set("preload_models", [])}>
                      清空
                    </button>
                  )}
                </div>
                <div className="row wrap">
                  {(draft.preload_models ?? []).map((p) => (
                    <span className="tag" key={p}>
                      {env?.models.find((m) => m.path === p)?.name ||
                        p.split(/[\\/]/).pop()?.replace(/\.gguf$/i, "")}
                      <button
                        className="link"
                        style={{ marginLeft: 6 }}
                        onClick={() =>
                          set("preload_models", (draft.preload_models ?? []).filter((x) => x !== p))
                        }
                      >
                        ✕
                      </button>
                    </span>
                  ))}
                  {(draft.preload_models ?? []).length === 0 && (
                    <span className="muted">空 = 启动不预加载，模型按需加载</span>
                  )}
                </div>
                <p className="muted" style={{ fontSize: 12, margin: 0 }}>
                  应用启动或重启模型服务后，会依次把这里选的模型加载进显存（最多{" "}
                  {Math.max(1, draft.max_loaded || 1)} 个，受「同时驻留模型数」限制）。
                  加载完在「运行 → 已驻留」里能看到它们。
                </p>
              </div>
            </div>
          </div>

          <div className="set-block">
            <h3>只允许加载（可选）</h3>
            <div className="set-item">
              <span className="nm">白名单</span>
              <div className="ctrl" style={{ flexDirection: "column", alignItems: "stretch", gap: 8 }}>
                <div className="row">
                  <select
                    style={{ minWidth: 260 }}
                    value={pickOnly2}
                    onChange={(e) => setPickOnly2(e.target.value)}
                  >
                    <option value="">选择一个模型…</option>
                    {rankModels(env?.models ?? [], env?.gpu.vram_total ?? 0)
                      .filter((m) => !(draft.only_load ?? []).includes(m.path))
                      .map((m) => (
                        <option key={m.path} value={m.path}>
                          {m.name} · {m.kind} · {m.quant || "未知量化"}
                        </option>
                      ))}
                  </select>
                  <button
                    className="btn sm"
                    onClick={() => {
                      const list = draft.only_load ?? [];
                      if (!pickOnly2) return toast("先选一个模型");
                      set("only_load", [...list, pickOnly2]);
                      setPickOnly2("");
                    }}
                  >
                    添加
                  </button>
                  {(draft.only_load ?? []).length > 0 && (
                    <button className="btn ghost sm" onClick={() => set("only_load", [])}>
                      清空（不限制）
                    </button>
                  )}
                </div>
                <div className="row wrap">
                  {(draft.only_load ?? []).map((p) => (
                    <span className="tag" key={p}>
                      {env?.models.find((m) => m.path === p)?.name ||
                        p.split(/[\\/]/).pop()?.replace(/\.gguf$/i, "")}
                      <button
                        className="link"
                        style={{ marginLeft: 6 }}
                        onClick={() =>
                          set("only_load", (draft.only_load ?? []).filter((x) => x !== p))
                        }
                      >
                        ✕
                      </button>
                    </span>
                  ))}
                  {(draft.only_load ?? []).length === 0 && (
                    <span className="muted">空 = 不限制，任何模型都能按需加载</span>
                  )}
                </div>
                <p className="muted" style={{ fontSize: 12, margin: 0 }}>
                  填了之后其他模型一律不加载：各页面下拉里只剩它们，局域网请求别的 model 会被直接拒绝并说明原因。
                  不想限制就留空。
                </p>
              </div>
            </div>
          </div>

          <div className="set-block">
            <h3>显卡与显存</h3>
            <div className="set-item">
              <span className="nm">GPU 层数（-1 全部）</span>
              <div className="ctrl">
                <input
                  type="number"
                  style={{ maxWidth: 120 }}
                  value={draft.gpu_layers}
                  onChange={(e) => set("gpu_layers", Number(e.target.value))}
                />
              </div>
            </div>
            <div className="set-item">
              <span className="nm">同时驻留显存的模型数</span>
              <div className="ctrl">
                <input
                  type="number"
                  style={{ maxWidth: 120 }}
                  value={draft.max_loaded}
                  onChange={(e) => set("max_loaded", Number(e.target.value))}
                />
                <span className="muted">超出后按最近最少使用自动卸载</span>
              </div>
            </div>
            <div className="set-item">
              <span className="nm">默认上下文长度</span>
              <div className="ctrl">
                <input
                  type="number"
                  style={{ maxWidth: 120 }}
                  value={draft.default_ctx}
                  onChange={(e) => set("default_ctx", Number(e.target.value))}
                />
                <span className="muted">
                  每个并发会话可用；{draft.default_parallel || 1} 路并行时服务端总上下文自动 ×
                  {draft.default_parallel || 1}
                </span>
              </div>
            </div>
            <div className="set-item">
              <span className="nm">CPU 线程数</span>
              <div className="ctrl">
                <input
                  type="number"
                  style={{ maxWidth: 120 }}
                  value={draft.default_threads}
                  onChange={(e) => set("default_threads", Number(e.target.value))}
                />
                <span className="muted">{env?.cpu.name} · {env?.cpu.threads} 线程</span>
              </div>
            </div>
          </div>
        </div>
      )}

      {tab === "engine" && (
        <div className="set-grid">
          <div className="set-block">
            <h3>llama.cpp</h3>
            <label className="field">
              <span>llama-server.exe 路径（空则自动查找）</span>
              <input
                type="text"
                value={draft.llama_server_path}
                placeholder="C:\\...\\llama-server.exe"
                onChange={(e) => set("llama_server_path", e.target.value)}
              />
            </label>
            <div className="row wrap">
              <span className="tag">当前版本：{env?.llama_build || "未检测到"}</span>
              {upd && <span className="tag">最新：{upd.llama_latest || upd.llama_build_latest || "?"}</span>}
              <button className="btn sm" onClick={check} disabled={checking}>
                {checking ? "检测中…" : "检测更新"}
              </button>
              <button
                className="btn primary sm"
                disabled={updating || !upd?.llama_has_update}
                onClick={async () => {
                  setUpdating(true);
                  try {
                    const p = await api.updateLlama();
                    toast(`已更新：${p}`);
                    await refresh();
                  } catch (e) {
                    toast(String(e));
                  }
                  setUpdating(false);
                }}
              >
                {updating ? "更新中…" : "下载并更新"}
              </button>
            </div>
            {upd?.notes && <div className="muted">{upd.notes.slice(0, 300)}</div>}
          </div>

          <div className="set-block">
            <h3>服务端口</h3>
            <div className="split">
              <label className="field">
                <span>对外端口（OpenAI 兼容，一个端口挂全部模型）</span>
                <input
                  type="number"
                  value={draft.service_port}
                  onChange={(e) => set("service_port", Number(e.target.value))}
                />
              </label>
              <label className="field">
                <span>内部 router 端口（不对外）</span>
                <input type="number" value={draft.router_port} onChange={(e) => set("router_port", Number(e.target.value))} />
              </label>
            </div>
            <div className="set-item">
              <span className="nm">打开软件时自动启动服务</span>
              <div className="ctrl">
                <span
                  className={`switch ${draft.auto_start_service ? "on" : ""}`}
                  onClick={() => set("auto_start_service", !draft.auto_start_service)}
                >
                  <i />
                </span>
              </div>
            </div>
            <div className="set-item">
              <span className="nm">允许局域网访问（同网段设备可调用，与「运行」页开关同步）</span>
              <div className="ctrl">
                <span
                  className={`switch ${draft.allow_lan ? "on" : ""}`}
                  onClick={() => set("allow_lan", !draft.allow_lan)}
                >
                  <i />
                </span>
              </div>
            </div>
          </div>

          <div className="set-block">
            <h3>API 密钥</h3>
            <div className="muted" style={{ marginBottom: 8 }}>
              填了密钥后，局域网设备调用必须带 <code>Authorization: Bearer &lt;密钥&gt;</code>（也支持{" "}
              <code>x-api-key</code> 或 <code>?api_key=</code>）。留空 = 不校验，同网段谁都能调。
            </div>
            <label className="field">
              <span>密钥（当前 {draft.api_key?.trim() ? "已启用" : "未启用，接口不校验"}）</span>
              <div className="row">
                <input
                  type={keyShown ? "text" : "password"}
                  value={draft.api_key ?? ""}
                  placeholder="点「生成」立即创建一个随机密钥"
                  onChange={(e) => set("api_key", e.target.value)}
                  style={{ flex: 1 }}
                />
                <button className="btn sm" onClick={() => setKeyShown((v) => !v)}>
                  {keyShown ? "隐藏" : "显示"}
                </button>
                <button
                  className="btn sm primary"
                  onClick={async () => {
                    try {
                      const k = await api.genApiKey();
                      set("api_key", k);
                      setKeyShown(true);
                      toast("已生成新密钥，记得点「保存设置」生效");
                    } catch (e) {
                      toast(`生成失败：${String(e)}`);
                    }
                  }}
                >
                  生成
                </button>
                <button
                  className="btn sm"
                  disabled={!draft.api_key?.trim()}
                  onClick={async () => {
                    try {
                      await navigator.clipboard.writeText(draft.api_key);
                      toast("密钥已复制");
                    } catch {
                      setKeyShown(true);
                      toast("复制被系统拦了，已切换成明文，手动选中复制");
                    }
                  }}
                >
                  复制
                </button>
                <button
                  className="btn sm"
                  disabled={!draft.api_key}
                  onClick={() => set("api_key", "")}
                >
                  清除
                </button>
              </div>
            </label>
            <div className="set-item">
              <span className="nm">本机调用免密钥（本机 127.0.0.1 直连时不校验，方便本地脚本）</span>
              <div className="ctrl">
                <span
                  className={`switch ${draft.api_key_local_free ? "on" : ""}`}
                  onClick={() => set("api_key_local_free", !draft.api_key_local_free)}
                >
                  <i />
                </span>
              </div>
            </div>
            <div className="sunk mono" style={{ fontSize: 12, marginTop: 8 }}>
              <div>
                curl http://{lanIp || "127.0.0.1"}:{draft.service_port}/v1/chat/completions \
              </div>
              <div>{"  "}-H "Authorization: Bearer {draft.api_key?.trim() ? draft.api_key : "<密钥>"}" \</div>
              <div>{"  "}-H "Content-Type: application/json" \</div>
              <div>{'  -d \'{"model":"模型名","messages":[{"role":"user","content":"你好"}]}\''}</div>
            </div>
            <div className="muted">
              密钥存在本机 settings.json 里（明文），改完点「保存设置」立即生效，不用重启服务；被拒绝的调用会记进操作日志，带 IP 和电脑名。
            </div>
          </div>
        </div>
      )}

      {tab === "api" && (
        <div className="set-grid">
          <div className="set-block">
            <h3>下载源</h3>
            <label className="field">
              <span>HuggingFace 镜像地址</span>
              <input type="text" value={draft.hf_endpoint} onChange={(e) => set("hf_endpoint", e.target.value)} />
            </label>
            <div className="muted">国内可以换成 hf-mirror.com 之类的镜像，魔搭是直连不用配。</div>
          </div>
          <div className="set-block">
            <h3>Ollama</h3>
            <label className="field">
              <span>Ollama 地址</span>
              <input type="text" value={draft.ollama_url} onChange={(e) => set("ollama_url", e.target.value)} />
            </label>
            <div className="set-item">
              <span className="nm">打开软件时自动启动 Ollama</span>
              <div className="ctrl">
                <span
                  className={`switch ${draft.auto_start_ollama ? "on" : ""}`}
                  onClick={() => set("auto_start_ollama", !draft.auto_start_ollama)}
                >
                  <i />
                </span>
              </div>
            </div>
            <div className="row">
              <span className="tag">{env?.ollama_running ? `运行中 ${env.ollama_version}` : "未运行"}</span>
              <button className="btn sm" onClick={() => api.ensureOllama().then(() => toast("已尝试启动 Ollama"))}>
                启动
              </button>
            </div>
          </div>
          <div className="set-block">
            <h3>本地接口</h3>
            <div className="sunk mono" style={{ fontSize: 12 }}>
              <div>OpenAI 兼容：http://127.0.0.1:{draft.service_port}/v1</div>
              <div>模型列表：http://127.0.0.1:{draft.service_port}/v1/models</div>
            </div>
          </div>
        </div>
      )}

      {tab === "advanced" && (
        <div className="set-grid">
          <div className="set-block">
            <h3>客户端更新</h3>
            <label className="field">
              <span>升级源仓库（GitHub Releases，填 owner/repo；读 latest 的 tag 与安装包）</span>
              <input
                type="text"
                value={draft.update_repo}
                placeholder="例如 akai-2015/akai-ai-tool"
                onChange={(e) => set("update_repo", e.target.value)}
              />
            </label>
            <label className="field">
              <span>备用 JSON 源（可选：version / url / notes；填了仓库就走仓库）</span>
              <input type="text" value={draft.update_feed} onChange={(e) => set("update_feed", e.target.value)} />
            </label>
            {appUpdateRow}
            {appUpdateStatus}
          </div>
          <div className="set-block">
            <h3>数据</h3>
            <div className="row">
              <button className="btn sm" onClick={() => api.fsOpen(draft.models_dir)}>
                打开模型目录
              </button>
              <button
                className="btn sm"
                onClick={() => {
                  localStorage.removeItem("locmodel.chats");
                  localStorage.removeItem("locmodel.agent.tasks");
                  localStorage.removeItem("locmodel.schedule");
                  toast("已清空对话与任务记录（模型文件未动）");
                }}
              >
                清空本地记录
              </button>
            </div>
            <div className="muted">清空只删除界面里的对话、任务、定时记录，不会删除任何模型文件。</div>
          </div>
        </div>
      )}

      {tab === "about" && (
        <div className="set-grid">
          <div className="set-block">
            <h3>版本更新</h3>
            {appUpdateRow}
            {appUpdateStatus}
            <div className="muted">升级源：{draft.update_repo || "未填（去「高级」里填 owner/repo）"}</div>
          </div>
          <div className="set-block">
            <h3>阿凯AI工具 · 本地模型台</h3>
            <div className="row wrap">
              <span className="tag">版本 {env?.app_version ?? "1.1.0"}</span>
              <span className="tag">Tauri 2 · llama.cpp</span>
              <span className="tag">单端口多模型</span>
            </div>
            <div className="muted">
              所有模型都在这台电脑上运行，对话不上传。模型文件、运行日志都在本机。
            </div>
            <div className="muted">
              客户端自身升级点上方「检查更新」；llama.cpp 推理引擎在「推理引擎」里单独升级，两者互不影响。
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
