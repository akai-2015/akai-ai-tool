import { useCallback, useEffect, useMemo, useState } from "react";
import { api, type ModelInfo } from "../api";
import { useApp, fmtSize, rankModels, bestModel, SPECIAL_MODEL } from "../appctx";
import { MODEL_FILTERS, modelMatches } from "../modelkind";
import { Icon, I, toast, poll } from "../ui";
import { bench, getTps, putTps, tpsLevel } from "../perf";

const CTX_OPTS: [string, string][] = [
  ["0", "自动"],
  ["8192", "8K"],
  ["16384", "16K"],
  ["32768", "32K"],
  ["65536", "64K"],
  ["131072", "128K"],
  ["262144", "256K"],
];
const LOAD_OPTS: [string, string][] = [
  ["", "自动"],
  ["none", "总是加 --no-mmap"],
  ["mmap", "不加（保留 mmap）"],
];
const THINK_OPTS: [string, string][] = [
  ["", "默认"],
  ["off", "关"],
  ["low", "低"],
  ["mid", "中"],
  ["high", "高"],
];
const FA_OPTS: [string, string][] = [
  ["", "自动"],
  ["on", "开"],
  ["off", "关"],
];
const KV_OPTS: [string, string][] = [
  ["", "默认 F16"],
  ["q8_0", "Q8_0"],
  ["q4_0", "Q4_0"],
];

export default function Run() {
  const { env, settings, tick, save, refresh } = useApp();
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [svc, setSvc] = useState<{ running: boolean; port: number | null }>({ running: false, port: null });
  const [gw, setGw] = useState<{ running: boolean; port: number }>({ running: false, port: 0 });
  const [busy, setBusy] = useState("");
  const [testing, setTesting] = useState("");
  const [starting, setStarting] = useState(false);
  const [log, setLog] = useState("");
  const [net, setNet] = useState<{ allow_lan: boolean; lan_ip: string; port: number }>({
    allow_lan: false,
    lan_ip: "",
    port: 0,
  });
  const [lanBusy, setLanBusy] = useState(false);

  /** 启动设置：选中的模型 + 它的启动参数（上下文、加载方式、思考模式、加速、高级参数） */
  type Launch = { ctx: number; load_mode: string; flash_attn: string; kv_type: string; think: string; extra: string };
  const [pick, setPick] = useState("");
  const [lp, setLp] = useState<Launch>({ ctx: 0, load_mode: "", flash_attn: "", kv_type: "", think: "", extra: "" });
  const [lpBusy, setLpBusy] = useState(false);
  const [showAdv, setShowAdv] = useState(false);

  const load = useCallback(async () => {
    try {
      const st = await api.serviceState();
      setSvc(st);
      setGw(await api.gatewayState());
      setNet(await api.netInfo());
      if (st.running) setModels(await api.listModels());
      else setModels([]);
    } catch {
      /* 服务切换中，下一轮再取 */
    }
  }, []);

  useEffect(() => {
    load();
    return poll(load, 6000);
  }, [load]);

  /** 选中模型后拉它的启动参数；模型列表刷新时也顺手同步一次 */
  useEffect(() => {
    if (!pick) return;
    let dead = false;
    api
      .launchParams(pick)
      .then((p) => {
        if (dead) return;
        setLp({
          ctx: p.ctx_override || 0,
          load_mode: p.load_mode || "",
          flash_attn: p.flash_attn || "",
          kv_type: p.kv_type || "",
          think: p.think || "",
          extra: p.extra || "",
        });
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [pick]);

  /** 没手动选过就默认选中「最优模型」，打开页面直接看到它的启动参数 */
  useEffect(() => {
    if (pick || !models.length) return;
    const b = bestModel(models, env?.gpu?.vram_total ?? 0);
    if (b) setPick(b.id);
  }, [pick, models, env?.gpu?.vram_total]);

  const saveLaunch = async (restart: boolean) => {
    if (!pick) return;
    setLpBusy(true);
    try {
      await api.saveLaunch({ id: pick, ...lp, restart });
      toast(restart ? "启动设置已保存，模型服务正在重启" : "启动设置已保存，重启服务后生效");
      if (restart) {
        await load();
        await refresh();
      }
    } catch (e) {
      // 保存失败必须把后端原话带出来，不能只弹「保存失败」
      toast(`保存失败：${String(e)}`);
    }
    setLpBusy(false);
  };

  const tpsOf = (id: string) => tick?.models.find((m) => m.id === id)?.tps ?? 0;
  const vramTotalMb = env?.gpu?.vram_total ?? 0;
  /** 按「最优模型」排序：下拉框、列表都从最好的开始，默认也选它 */
  const ranked = useMemo(() => rankModels(models, vramTotalMb), [models, vramTotalMb]);
  const loaded = useMemo(() => models.filter((m) => m.status === "loaded"), [models]);
  const loading = useMemo(() => models.filter((m) => m.status === "loading"), [models]);
  const idle = useMemo(() => models.filter((m) => m.status !== "loaded" && m.status !== "loading"), [models]);
  const [kindF, setKindF] = useState("全部");
  const idleShown = useMemo(() => {
    // 列表顺序也按最优排，第一个就是最该先试的那个
    const order = new Map(ranked.map((m, i) => [m.id, i]));
    return idle
      .filter((m) => modelMatches(m.kind, m.display || m.id, kindF))
      .sort((a, b) => (order.get(a.id) ?? 1e9) - (order.get(b.id) ?? 1e9));
  }, [idle, kindF, ranked]);
  const countOf = (f: string) => idle.filter((m) => modelMatches(m.kind, m.display || m.id, f)).length;
  const residentMb = loaded.reduce((a, m) => a + (m.vram_mb || 0), 0);
  const vramTotal = env?.gpu?.vram_total ?? 0;
  /** 估算显存吃掉总显存 92% 以上，基本装不下，需要提示 */
  const overVram = (mb: number) => vramTotal > 0 && mb > vramTotal * 0.92;
  const max = settings?.max_loaded ?? 3;
  const pickModel = useMemo(() => models.find((m) => m.id === pick), [models, pick]);

  /**
   * 智能推荐：只看两个确定的量——模型大小占显存的比例、模型自己声明的最长上下文。
   * 模型越大，留给 KV 缓存的显存越少，上下文就越要收着点，否则加载成功、一发长消息就炸。
   */
  const rec = useMemo(() => {
    if (!pickModel) return null;
    const vramMb = env?.gpu?.vram_total ?? 0;
    const sizeMb = pickModel.size_mb || 0;
    const maxCtx = pickModel.n_ctx_train || 0;
    const hasGpu = vramMb > 0;
    const ratio = hasGpu ? sizeMb / vramMb : 1;
    let ctx = !hasGpu ? 8192 : ratio <= 0.4 ? 32768 : ratio <= 0.6 ? 16384 : ratio <= 0.8 ? 8192 : 4096;
    const capNote: string[] = [];
    if (maxCtx > 0 && ctx > maxCtx) {
      capNote.push(`模型自己最长只支持 ${Math.round(maxCtx / 1024)}K，已按它封顶`);
      ctx = maxCtx;
    }
    const kv = ratio > 0.55 ? "q8_0" : "";
    const flash = hasGpu ? "on" : "";
    const loadMode = !hasGpu || ratio >= 0.9 ? "none" : "";
    const why: string[] = [];
    why.push(
      hasGpu
        ? `模型 ${fmtSize(sizeMb)} 占显存 ${fmtSize(vramMb)} 的 ${Math.round(ratio * 100)}%，单槽 ${Math.round(ctx / 1024)}K 给 KV 缓存和计算留了余量`
        : "没检测到可用显卡，只能 CPU 跑，上下文压到 8K 先保速度"
    );
    why.push(
      kv === "q8_0"
        ? "模型已经占了六成以上显存，KV 缓存改用 Q8_0 大约省一半（配合 Flash Attention，精度损失很小）"
        : "显存还宽裕，KV 缓存保持默认 F16，精度最好"
    );
    if (flash === "on") why.push("开 Flash Attention：注意力计算更快，KV 量化也要求它开着");
    if (loadMode === "none") why.push("模型快占满显存，用 --no-mmap 整块读进内存，避免加载时反复换页");
    why.push(...capNote);
    why.push("这只是起点：显存不够就往下调一档，模型跑不动就先卸载别的模型");
    return { ctx, kv, flash, loadMode, why };
  }, [pickModel, env?.gpu?.vram_total]);


  const start = async () => {
    setStarting(true);
    try {
      const p = await api.serviceStart();
      toast(`模型服务已启动 · 端口 ${p}`);
      await load();
      await refresh();
    } catch (e) {
      toast(String(e));
    }
    setStarting(false);
  };

  const stop = async () => {
    await api.serviceStop();
    toast("模型服务已停止");
    await load();
    await refresh();
  };

  const restart = async () => {
    setStarting(true);
    try {
      const p = await api.serviceRestart();
      toast(`模型服务已重启 · 端口 ${p}`);
      await load();
      await refresh();
    } catch (e) {
      toast(String(e));
    }
    setStarting(false);
  };

  const toggleLan = async () => {
    setLanBusy(true);
    try {
      const r = await api.setAllowLan(!net.allow_lan);
      toast(r.allow_lan ? `已开启局域网访问 · http://${r.lan_ip}:${r.port}/v1` : "已关闭，只有本机能调用");
      await load();
    } catch (e) {
      toast(String(e));
    }
    setLanBusy(false);
  };

  const doLoad = async (m: ModelInfo) => {
    setBusy(m.id);
    try {
      await api.loadModel(m.id);
      toast(`已加载 ${m.display || m.id}`);
      await load();
    } catch (e) {
      toast(String(e));
    }
    setBusy("");
  };

  const doUnload = async (m: ModelInfo) => {
    setBusy(m.id);
    try {
      await api.unloadModel(m.id);
      toast(`已卸载 ${m.display || m.id}`);
      await load();
    } catch (e) {
      toast(String(e));
    }
    setBusy("");
  };

  const changeMax = async (n: number) => {
    if (!settings) return;
    if (n === max) return;
    const ok = n > loaded.length || confirm("驻留数小于当前已加载模型数，保存后会重启服务并释放已加载模型，继续？");
    if (!ok) return;
    await save({ ...settings, max_loaded: n });
    const r = await api.setMaxLoaded(n);
    toast(r.running ? `已允许同时驻留 ${n} 个模型，服务已重启` : `已允许同时驻留 ${n} 个模型`);
    await load();
  };

  const measure = async (m: ModelInfo) => {
    if (!gw.running) return toast("先启动模型服务");
    setTesting(m.id);
    try {
      if (m.status !== "loaded") {
        toast(`正在加载 ${m.display || m.id}…`);
        await api.loadModel(m.id);
      }
      const t = await bench(m.id, gw.port);
      putTps(m.path, t);
      putTps(m.id, t);
      toast(`${m.display || m.id} 实测 ${t.toFixed(1)} tok/s`);
      await load();
    } catch (e) {
      toast(String(e));
    }
    setTesting("");
  };

  const base = `http://127.0.0.1:${gw.port || env?.service_port || 18080}/v1`;
  const lanBase = net.allow_lan && net.lan_ip ? `http://${net.lan_ip}:${net.port || gw.port}/v1` : "";
  const copy = async (t: string) => {
    try {
      await navigator.clipboard.writeText(t);
      toast("已复制");
    } catch {
      toast("复制失败，请手动选择");
    }
  };

  return (
    <div className="page wide">
      <div className="page-h">
        <div className="ph-txt">
          <h1>运行</h1>
          <span className="sub">一个端口挂多个模型，按需加载、常驻不换端口，和 Ollama 一样用</span>
        </div>
        <div className="row">
          <button className="btn sm" onClick={() => api.openPath(settings?.models_dir || "").catch(() => {})}>
            <Icon d={I.folder} /> 模型目录
          </button>
        </div>
      </div>

      <div className="run-hero">
        <div className="panel svc">
          <div className="svc-top">
            <div className="svc-state">
              <span className={`pulse ${svc.running ? "on" : ""}`} />
              <div>
                <b>{svc.running ? "模型服务运行中" : "模型服务未启动"}</b>
                <div className="svc-port">
                  {svc.running
                    ? `${base}${lanBase ? ` · 局域网 ${lanBase}` : ""} · 已驻留 ${loaded.length}/${max}`
                    : "启动后即可在对话、Agent 和外部程序里调用"}
                </div>
              </div>
            </div>
            <div className="svc-actions">
              {svc.running ? (
                <button className="btn sm" onClick={stop}>
                  停止
                </button>
              ) : (
                <button className="btn primary sm" onClick={start} disabled={starting}>
                  {starting ? "启动中…" : "启动服务"}
                </button>
              )}
            </div>
          </div>

          <div className="maxrow">
            <div>
              <div style={{ fontSize: 12.5 }}>同时驻留模型数</div>
              <div className="muted" style={{ fontSize: 11.5 }}>
                超出显存会互相挤占，建议 2～3 个；改动会重启服务
              </div>
            </div>
            <div className="stepper">
              <button onClick={() => changeMax(Math.max(1, max - 1))} disabled={max <= 1}>
                −
              </button>
              <b>{max}</b>
              <button onClick={() => changeMax(Math.min(8, max + 1))} disabled={max >= 8}>
                +
              </button>
            </div>
          </div>

          <div className="maxrow">
            <div>
              <div style={{ fontSize: 12.5 }}>局域网访问</div>
              <div className="muted" style={{ fontSize: 11.5 }}>
                {net.allow_lan
                  ? `同网段设备可用 ${lanBase || "本机 IP"} 调用；切换会重启一次网关`
                  : "关闭时只有本机 127.0.0.1 能调用，避免同网段设备乱用你的显卡"}
              </div>
              <div className="muted" style={{ fontSize: 11.5 }}>
                模型没驻留时，第一个请求要等它加载（大模型 5–6 秒）；想秒回先在下面点「加载」把常用模型驻留
              </div>
            </div>
            <button
              className={`switch ${net.allow_lan ? "on" : ""}`}
              onClick={toggleLan}
              disabled={lanBusy}
              title={net.allow_lan ? "关闭局域网访问" : "开启局域网访问"}
            >
              <i />
            </button>
          </div>

          <div className="row" style={{ gap: 14, fontSize: 12, color: "var(--text-3)" }}>
            <span>
              已驻留显存 <b className="mono" style={{ color: "var(--text)" }}>{fmtSize(residentMb)}</b>
            </span>
            <span>显卡上限 {fmtSize(env?.gpu?.vram_total ?? 0)}</span>
            <span>模型 {models.length} 个</span>
          </div>
        </div>

        <div className="panel svc">
          <h3 style={{ fontSize: 13 }}>外部程序调用</h3>
          <div className="api-mini">
            <span className="mono">{lanBase || base}</span>
            <span>OpenAI 兼容地址，客户端填到这里即可，后面的路径由客户端自己拼</span>
            <span>model 填下面任意模型 id，未加载会自动加载</span>
          </div>
          <div className="row">
            <button className="btn sm" onClick={() => copy(lanBase || base)}>
              复制接口地址
            </button>
            <button className="btn sm ghost" onClick={() => api.serviceLog(200).then(setLog).catch((e) => toast(String(e)))}>
              查看服务日志
            </button>
          </div>
          {log && <pre className="logbox">{log}</pre>}
        </div>
      </div>

      <div className="section-h">
        <h2>已驻留</h2>
        <span className="muted">
          {loaded.length} 个 · 合计 {fmtSize(residentMb)}
        </span>
      </div>

      {loaded.length + loading.length === 0 ? (
        <div className="panel empty">
          <div>还没有模型驻留。在下面点「加载」，或在「对话」里直接发消息，会按需自动加载。</div>
          {(settings ? [...(settings.preload_models ?? []), ...(settings.only_load ?? [])] : []).length > 0 && (
            <div style={{ marginTop: 8 }}>
              预设加载：
              {[...(settings!.preload_models ?? []), ...(settings!.only_load ?? [])]
                .filter((p, i, a) => a.indexOf(p) === i)
                .map((p) => p.split(/[\\/]/).pop()?.replace(/\.gguf$/i, ""))
                .join("、")}
              {" "}
              <button
                className="btn sm"
                onClick={async () => {
                  const list = [
                    ...(settings!.preload_models ?? []),
                    ...(settings!.only_load ?? []),
                  ].filter((p, i, a) => a.indexOf(p) === i);
                  for (const p of list) {
                    try {
                      await api.loadModel(p);
                    } catch (e) {
                      toast(`加载失败：${String(e)}`);
                    }
                  }
                  await load();
                }}
              >
                现在加载这些
              </button>
            </div>
          )}
        </div>
      ) : (
        <div className="resident">
          {[...loading, ...loaded].map((m) => (
            <div className="rmodel loaded" key={m.id}>
              <div className="rh">
                <b>{m.display || m.id}</b>
                <span className={`tier ${m.status === "loaded" ? "fast" : "ok"}`}>
                  {m.status === "loaded" ? "已驻留" : "加载中"}
                </span>
              </div>
              <div className="meta">
                <span>{m.quant || "—"}</span>
                <span>{m.kind}</span>
                <span>{m.size_mb ? fmtSize(m.size_mb) : "—"}</span>
                {!!m.vram_mb && <span>{fmtSize(m.vram_mb)} 显存{m.vram_est ? "·估" : ""}</span>}
                {!!m.ctx && <span>ctx {m.ctx}</span>}
              </div>
              <div className="rf">
                <span className="tps">
                  {(() => {
                    const live = Math.round(tpsOf(m.id));
                    const baked = Math.round(getTps(m.path) || getTps(m.id));
                    if (live > 0) {
                      return (
                        <>
                          {live}
                          <small>tok/s 实时</small>
                        </>
                      );
                    }
                    if (baked > 0) {
                      return (
                        <>
                          {baked}
                          <small>tok/s 实测</small>
                        </>
                      );
                    }
                    return (
                      <span className="muted" style={{ fontSize: 11.5 }}>
                        速度未测
                      </span>
                    );
                  })()}
                </span>
                <button className="btn sm danger" disabled={busy === m.id} onClick={() => doUnload(m)}>
                  卸载
                </button>
              </div>
            </div>
          ))}
        </div>
      )}

      <div className="section-h">
        <h2>启动设置</h2>
        <span className="muted">
          上下文、加载方式、思考模式存到这个模型身上，重启模型服务后生效
        </span>
      </div>

      <div className="panel" style={{ padding: "14px 16px" }}>
        <div className="row" style={{ gap: 10, flexWrap: "wrap", alignItems: "center" }}>
          <select
            className="inp"
            style={{ minWidth: 320 }}
            value={pick}
            onChange={(e) => setPick(e.target.value)}
          >
            <option value="">选一个模型，配置它的启动方式…</option>
            {ranked
              .filter((m) => !SPECIAL_MODEL.test(m.path || m.id))
              .map((m) => (
              <option key={m.id} value={m.id}>
                {(m.display || m.id) + ` · ${m.kind}` + (m.status === "loaded" ? " · 已驻留" : "")}
              </option>
            ))}
          </select>
          {pick && pickModel && (
            <span className="muted" style={{ fontSize: 12 }}>
              {pickModel.size_mb ? fmtSize(pickModel.size_mb) : ""}
              {pickModel.n_ctx_train ? ` · 模型最长支持 ${Math.round(pickModel.n_ctx_train / 1024)}K` : ""}
              {` · 单槽上下文 ${Math.round((lp.ctx || settings?.default_ctx || 0) / 1024)}K`}
            </span>
          )}
        </div>

        {pick && rec && (
          <div
            style={{
              marginTop: 12,
              padding: "10px 12px",
              border: "1px dashed var(--line)",
              borderRadius: 10,
            }}
          >
            <div className="row" style={{ justifyContent: "space-between", alignItems: "center" }}>
              <b style={{ fontSize: 13 }}>智能推荐</b>
              <button
                className="btn sm"
                onClick={() =>
                  setLp({ ...lp, ctx: rec.ctx, kv_type: rec.kv, flash_attn: rec.flash, load_mode: rec.loadMode })
                }
              >
                套用推荐
              </button>
            </div>
            <div className="row" style={{ gap: 8, marginTop: 8, flexWrap: "wrap" }}>
              <span className="tag">上下文 {Math.round(rec.ctx / 1024)}K</span>
              <span className="tag">KV {rec.kv ? "Q8_0" : "默认 F16"}</span>
              <span className="tag">Flash Attention {rec.flash === "on" ? "开" : "自动"}</span>
              <span className="tag">加载方式 {rec.loadMode === "none" ? "总是 --no-mmap" : "自动"}</span>
            </div>
            <ul className="muted" style={{ margin: "8px 0 0", paddingLeft: 18, fontSize: 12, lineHeight: 1.75 }}>
              {rec.why.map((w, i) => (
                <li key={i}>{w}</li>
              ))}
            </ul>
          </div>
        )}

        {pick && (
          <>
            <div style={{ marginTop: 14 }}>
              <div className="row" style={{ justifyContent: "space-between", alignItems: "baseline" }}>
                <b style={{ fontSize: 13 }}>上下文长度</b>
                <span className="muted" style={{ fontSize: 11.5 }}>
                  整个模型一个会话用满这个长度（并发 1）；越长越能读长文档，但更占显存
                </span>
              </div>
              <div className="filters" style={{ margin: "8px 0 0" }}>
                {CTX_OPTS.map(([v, label]) => (
                  <button
                    key={v}
                    className={`chip ${(lp.ctx || 0) === Number(v) ? "on" : ""}`}
                    onClick={() => setLp({ ...lp, ctx: Number(v) })}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div style={{ marginTop: 14 }}>
              <div className="row" style={{ justifyContent: "space-between", alignItems: "baseline" }}>
                <b style={{ fontSize: 13 }}>加载方式</b>
                <span className="muted" style={{ fontSize: 11.5 }}>
                  关掉 mmap 会整块读进内存，机械硬盘上更稳，但要多留一份内存
                </span>
              </div>
              <div className="filters" style={{ margin: "8px 0 0" }}>
                {LOAD_OPTS.map(([v, label]) => (
                  <button
                    key={v}
                    className={`chip ${lp.load_mode === v ? "on" : ""}`}
                    onClick={() => setLp({ ...lp, load_mode: v })}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div style={{ marginTop: 14 }}>
              <div className="row" style={{ justifyContent: "space-between", alignItems: "baseline" }}>
                <b style={{ fontSize: 13 }}>思考模式</b>
                <span className="muted" style={{ fontSize: 11.5 }}>
                  先想再答，更准但更慢；只有带思考能力的模型（Qwen3 等）才有效
                </span>
              </div>
              <div className="filters" style={{ margin: "8px 0 0" }}>
                {THINK_OPTS.map(([v, label]) => (
                  <button
                    key={v}
                    className={`chip ${lp.think === v ? "on" : ""}`}
                    onClick={() => setLp({ ...lp, think: v })}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div style={{ marginTop: 14 }}>
              <div className="row" style={{ justifyContent: "space-between", alignItems: "baseline" }}>
                <b style={{ fontSize: 13 }}>推理加速</b>
                <span className="muted" style={{ fontSize: 11.5 }}>
                  KV 量化能省显存，但必须开 Flash Attention
                </span>
              </div>
              <div className="row" style={{ gap: 18, marginTop: 8, flexWrap: "wrap" }}>
                <div className="row" style={{ gap: 6, alignItems: "center" }}>
                  <span className="muted" style={{ fontSize: 12 }}>
                    Flash Attention
                  </span>
                  {FA_OPTS.map(([v, label]) => (
                    <button
                      key={v}
                      className={`chip ${lp.flash_attn === v ? "on" : ""}`}
                      onClick={() => setLp({ ...lp, flash_attn: v })}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                <div className="row" style={{ gap: 6, alignItems: "center" }}>
                  <span className="muted" style={{ fontSize: 12 }}>
                    KV 缓存
                  </span>
                  {KV_OPTS.map(([v, label]) => (
                    <button
                      key={v}
                      className={`chip ${lp.kv_type === v ? "on" : ""}`}
                      onClick={() => setLp({ ...lp, kv_type: v })}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            <div style={{ marginTop: 14 }}>
              <button className="btn sm ghost" onClick={() => setShowAdv(!showAdv)}>
                {showAdv ? "▾" : "▸"} 高级：启动参数
              </button>
              {showAdv && (
                <textarea
                  className="inp"
                  style={{ width: "100%", height: 84, marginTop: 8, fontFamily: "var(--mono)", fontSize: 12 }}
                  placeholder="一行一个参数，例如：&#10;--mlock&#10;--no-warmup&#10;--rope-scaling yarn"
                  value={lp.extra}
                  onChange={(e) => setLp({ ...lp, extra: e.target.value })}
                />
              )}
            </div>

            <div className="row" style={{ gap: 8, marginTop: 14 }}>
              <button className="btn sm" disabled={lpBusy} onClick={() => saveLaunch(false)}>
                保存
              </button>
              <button className="btn sm primary" disabled={lpBusy} onClick={() => saveLaunch(true)}>
                {lpBusy ? "保存中…" : "保存并重启服务"}
              </button>
              <span className="muted" style={{ fontSize: 11.5 }}>
                重启会卸载当前所有模型，之后点「加载」按新设置重新加载
              </span>
            </div>
          </>
        )}
      </div>

      <div className="section-h">
        <h2>全部模型</h2>
        <span className="muted">点「加载」把模型放进显存，多个模型可以同时驻留</span>
      </div>

      <div className="filters" style={{ margin: "0 0 10px", alignItems: "center" }}>
        {MODEL_FILTERS.map((f) => {
          const n = f === "全部" ? idle.length : countOf(f);
          return (
            <button key={f} className={`chip ${kindF === f ? "on" : ""}`} onClick={() => setKindF(f)}>
              {f}
              {f !== "全部" && !!n && <span className="cnt">{n}</span>}
            </button>
          );
        })}
        <span style={{ flex: 1 }} />
        <span className="muted" style={{ fontSize: 12 }}>
          显示 {idleShown.length} / {idle.length} 个
        </span>
      </div>

      {!svc.running ? (
        <div className="panel empty">
          <div>服务未启动，先点上方「启动服务」。</div>
          <div className="row" style={{ justifyContent: "center", marginTop: 10 }}>
            <button className="btn primary sm" onClick={start} disabled={starting}>
              {starting ? "启动中…" : "启动服务"}
            </button>
          </div>
        </div>
      ) : models.length === 0 ? (
        <div className="panel empty">
          <div>模型服务在跑，但一个模型都没读出来。</div>
          <div className="muted" style={{ marginTop: 4 }}>
            多半是内部路由进程没起来，点下面重新拉一次；还不行就去「设置」确认模型目录是 D:\AI-Models。
          </div>
          <div className="row" style={{ justifyContent: "center", marginTop: 10 }}>
            <button className="btn primary sm" onClick={restart} disabled={starting}>
              {starting ? "重启中…" : "重新启动模型服务"}
            </button>
            <button className="btn sm" onClick={load}>
              再读一次
            </button>
          </div>
        </div>
      ) : (
        <div className="tbl">
          <div className="tbl-h">
            <span className="c-name">模型</span>
            <span className="c-type">类型</span>
            <span className="c-size">大小</span>
            <span className="c-q">显存</span>
            <span className="c-st">速度</span>
            <span className="c-act" style={{ flexBasis: 118 }} />
          </div>
          {idleShown.map((m) => {
            // 草稿 / 投影文件不能单独加载，测速也会失败，直接不给按
            const special = SPECIAL_MODEL.test(m.path || m.id);
            return (
            <div className="tbl-r" key={m.id}>
              <div className="proc-name c-name">
                <b>{m.display || m.id}</b>
                <span>{m.id}</span>
              </div>
              <span className="tag c-type">{m.kind}</span>
              <span className="mono c-size" style={{ color: "var(--text-3)" }}>
                {m.size_mb ? fmtSize(m.size_mb) : "—"}
              </span>
              <span className="mono c-q" style={{ color: "var(--text-3)" }} title={special ? "草稿 / 投影文件跟着主模型跑，不单独占显存" : undefined}>
                {special ? "—" : m.vram_mb ? (
                  <>
                    {fmtSize(m.vram_mb)}
                    {m.vram_est ? "·估" : ""}
                    {overVram(m.vram_mb) && (
                      <em
                        className="vram-over"
                        title={`估算 ${fmtSize(m.vram_mb)}，超过本机显存 ${fmtSize(vramTotal)}，加载后会有一部分放到内存里，速度明显变慢`}
                      >
                        超限
                      </em>
                    )}
                  </>
                ) : "—"}
              </span>
              <span className="c-st">
                {(() => {
                  if (special) return <span className="muted" style={{ fontSize: 11.5 }}>—</span>;
                  const t = Math.round(getTps(m.path) || getTps(m.id));
                  if (!t) return <span className="muted" style={{ fontSize: 11.5 }}>未测</span>;
                  return <span className={`tier ${tpsLevel(t)}`}>{t}</span>;
                })()}
              </span>
              <div className="c-act" style={{ flexBasis: 118, gap: 4 }}>
                <button
                  className="btn sm ghost"
                  disabled={testing === m.id || special}
                  title={special ? "草稿 / 投影文件不能单独加载，测速没有意义" : "实测一下 tok/s"}
                  onClick={() => measure(m)}
                >
                  {testing === m.id ? "测速中" : "测速"}
                </button>
                {special ? (
                  <span className="tag" title="草稿 / 投影文件，只能配合主模型使用，单独加载会失败">
                    不能单独加载
                  </span>
                ) : (
                  <button className="btn sm soft" disabled={busy === m.id} onClick={() => doLoad(m)}>
                    {busy === m.id ? "加载中…" : "加载"}
                  </button>
                )}
              </div>
            </div>
            );
          })}
          {idleShown.length === 0 && (
            <div className="empty" style={{ padding: "26px 16px" }}>
              {idle.length === 0 ? "没有可加载的模型了，所有模型都在显存里。" : `没有「${kindF}」类模型，切回「全部」看看。`}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

