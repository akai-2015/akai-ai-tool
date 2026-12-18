import { useEffect, useState } from "react";
import { api, type HfRepo, type RecModel } from "../api";
import { useApp, GB, fitBounds, fmtSize } from "../appctx";
import { toast } from "../ui";

const PARAM_RE = /(\d+(?:\.\d+)?)\s*[bB](?![a-zA-Z0-9])/;
const BPP: [RegExp, number][] = [
  [/BF16|F16/i, 2],
  [/Q8|Q9/i, 1.06],
  [/Q6/i, 0.82],
  [/Q5/i, 0.72],
  [/Q4|IQ4/i, 0.59],
  [/Q3|IQ3/i, 0.46],
  [/Q2|IQ2|IQ1/i, 0.34],
];

/** 把 HF / 魔搭 搜到的仓库换算成「这台电脑能不能跑」的推荐条目 */
const buildRec = (r: HfRepo & { src: string }, totalGb: number): RecModel => {
  const seg = r.id.split("/").pop() || r.id;
  const m = seg.match(PARAM_RE);
  const params = m ? parseFloat(m[1]) : 0;
  const quant = (seg.match(/BF16|F16|IQ\d[_A-Z0-9]*|Q\d[_A-Z0-9]*/i)?.[0] ?? "Q4_K_M").toUpperCase();
  const bpp = BPP.find(([re]) => re.test(quant))?.[1] ?? 0.59;
  const vram = params ? params * bpp * 1.15 + 0.8 : 0;
  const fit = !vram ? "规模未知" : vram < totalGb * 0.9 ? "全量上卡" : vram < totalGb ? "刚好塞下" : "需要分层";
  const kind = /whisper|tts|speech|asr/i.test(r.id)
    ? "语音"
    : /embed|bge|gte|e5[-_]|rerank/i.test(r.id)
      ? "嵌入"
      : /coder|code/i.test(r.id)
        ? "编程"
        : /(^|[-_/])(vl|vision)|llava|minicpm-v|internvl/i.test(r.id)
          ? "视觉"
          : "文本";
  return {
    name: seg,
    repo: r.id,
    kind,
    params_b: params,
    quant,
    vram_gb: vram,
    est_tps: 0,
    fit,
    downloads: r.downloads,
    updated: r.updated,
    source: r.src,
  };
};

const fmtCount = (n?: number) => (!n ? "0" : n >= 10000 ? `${(n / 10000).toFixed(1)}万` : String(n));

export default function Overview() {
  const { env, tick, refresh, goto, setFocusModel, goDownload } = useApp();
  const [recs, setRecs] = useState<RecModel[]>([]);
  const [busy, setBusy] = useState(false);

  const load = async () => {
    const totalGb = (env?.gpu.vram_total ?? 0) / 1024;
    const kws = ["qwen3 gguf", "gemma3 gguf", "qwen2.5 gguf"];
    try {
      const all = (
        await Promise.all(
          kws.flatMap((kw) => [
            api.hfSearch(kw).then((l) => l.map((r) => ({ ...r, src: "hf" }))).catch(() => [] as (HfRepo & { src: string })[]),
            api.msSearch(kw).then((l) => l.map((r) => ({ ...r, src: "ms" }))).catch(() => [] as (HfRepo & { src: string })[]),
          ])
        )
      ).flat();
      const seen = new Set<string>();
      const merged = all
        .filter((r) => {
          const k = r.id.toLowerCase();
          if (/diffus|flux|sdxl|upscal|tts-vocoder|whisper-turbo-.*-hf/i.test(k)) return false;
          if (seen.has(k)) return false;
          seen.add(k);
          return true;
        })
        .sort((a, b) => b.downloads - a.downloads);
      setRecs(merged.map((r) => buildRec(r, totalGb)));
    } catch {
      setRecs([]);
    }
  };

  useEffect(() => {
    load();
  }, [env?.models.length]);

  if (!env) return <div className="page"><div className="empty">正在检测硬件…</div></div>;

  const gpu = tick?.gpu ?? env.gpu;
  const mem = tick?.mem ?? env.memory;
  const disk = tick?.disk ?? env.disk;
  const cpu = tick?.cpu ?? env.cpu;
  const vramGB = GB(gpu.vram_total);
  const usedGB = GB(gpu.vram_used);
  const ramGB = GB(mem.total_mb);
  const ramAvail = GB(mem.avail_mb);
  const bounds = fitBounds(gpu.vram_total);
  const total = Math.max(vramGB + ramGB + Math.max(disk.free_gb, 1), 1);

  const pick = (() => {
    // 只推荐这张卡真能装下的文本 / 视觉模型，装不下或规模未知的不当首选
    const fits = recs.filter(
      (r) => (r.fit === "全量上卡" || r.fit === "刚好塞下") && r.params_b > 0 && (r.kind === "文本" || r.kind === "视觉")
    );
    return fits.slice().sort((a, b) => b.params_b - a.params_b)[0] ?? recs[0];
  })();
  const rest = recs
    .filter((r) => r !== pick && (r.fit === "全量上卡" || r.fit === "刚好塞下"))
    .slice(0, 3);

  const recheck = async () => {
    setBusy(true);
    await refresh();
    await load();
    setBusy(false);
    toast("硬件信息已重新检测");
  };

  const runRec = async (r: RecModel) => {
    const local = env.models.find((m) => m.name.toLowerCase().includes(r.name.toLowerCase().slice(0, 8)));
    // 本机没有这个模型：带着仓库地址和量化直接跳到「下载」页，别只是把人丢到模型页自己找
    if (!local) {
      goDownload({ repo: r.repo, src: r.source === "ms" ? "ms" : "hf", quant: r.quant, auto: true });
      toast(`正在准备下载 ${r.repo} · ${r.quant}`);
      return;
    }
    setFocusModel(local.path);
    goto("run");
  };

  return (
    <div className="page">
      <div className="page-h">
        <div className="ph-txt">
          <h1>概览</h1>
          <span className="sub">这台电脑能跑多大的模型，以及先装哪个</span>
        </div>
        <div className="row">
          <button className="btn sm" onClick={recheck} disabled={busy}>
            {busy ? "检测中…" : "重新检测硬件"}
          </button>
        </div>
      </div>
      <section className="machine">
        <div className="m-top">
          <div className="verdict">
            <h2>这台电脑能流畅运行的模型</h2>
            <p className="lede">
              显存不够时自动分层到内存和硬盘，速度会降但不会崩。MoE 模型只看激活参数，这台电脑最大约{" "}
              {bounds.moe}B。
            </p>
            <div className="ruler">
              <div className="track">
                <div
                  className="seg gpu"
                  style={{ width: `${(vramGB / total) * 100}%` }}
                  title="显卡显存"
                >
                  {vramGB > 0 ? `${Math.round(vramGB)}G` : ""}
                </div>
                <div className="seg ram" style={{ width: `${(ramGB / total) * 100}%` }} title="内存">
                  {Math.round(ramGB)}G 内存
                </div>
                <div
                  className="seg disk"
                  style={{ width: `${(Math.max(disk.free_gb, 1) / total) * 100}%` }}
                  title="可用硬盘"
                >
                  {disk.free_gb > 0 ? `${Math.round(disk.free_gb)}G 硬盘` : ""}
                </div>
                <div
                  className="pin"
                  style={{ left: `${Math.min(97, ((bounds.base * 0.68) / total) * 100)}%` }}
                />
              </div>
            </div>
            <p className="cap">
              标尺按「显存 + 内存 + 可用硬盘」叠加，圆点是约 {bounds.base}B / Q4 模型的大小；超出显存的部分会自动落到内存。
            </p>
            <div className="row" style={{ marginTop: 12 }}>
              <span className="muted">本机已装 {env.models.length} 个模型</span>
            </div>
          </div>

          <div className="stack">
            <dl className="specs">
              <div className="spec">
                <dt>显卡</dt>
                <dd>
                  <b>{gpu.available ? gpu.name : "未检测到独显"}</b>
                  <br />
                  <span>
                    {gpu.available
                      ? `${Math.round(vramGB)}G 显存 · 已用 ${usedGB.toFixed(1)}G · ${gpu.util}% · ${gpu.temp}℃`
                      : "只能用 CPU 跑，速度会慢很多"}
                  </span>
                </dd>
              </div>
              <div className="spec">
                <dt>处理器</dt>
                <dd>
                  <b>{cpu.name || "未知处理器"}</b>
                  <br />
                  <span>
                    {cpu.cores} 核 {cpu.threads} 线程 · 占用 {Math.round(cpu.pct)}%
                  </span>
                </dd>
              </div>
              <div className="spec">
                <dt>内存</dt>
                <dd>
                  <b>{Math.round(ramGB)}G</b>
                  <br />
                  <span>
                    可用 {ramAvail.toFixed(0)}G · 占用 {Math.round(mem.pct)}%
                  </span>
                </dd>
              </div>
              <div className="spec">
                <dt>模型盘</dt>
                <dd>
                  <b>
                    {disk.drive || "--"} 剩余 {disk.free_gb.toFixed(0)}G
                  </b>
                  <br />
                  <span>
                    共 {disk.total_gb.toFixed(0)}G · {disk.ssd ? "固态" : "机械"} ·{" "}
                    <button className="link" onClick={() => goto("settings")}>
                      更改
                    </button>
                  </span>
                </dd>
              </div>
            </dl>
          </div>
        </div>

        <div className="recs">
          <div className="section-h">
            <h2>为这台电脑推荐</h2>
            <button className="link" onClick={() => goto("models")}>
              全部模型
            </button>
          </div>

          {pick ? (
            <article className="pick">
              <div className="pick-main">
                <div className="pick-title">
                  <h3>{pick.name}</h3>
                  <span className="muted">
                    {pick.kind} · {pick.repo} · {pick.source === "hf" ? "HuggingFace" : "魔搭"}
                  </span>
                </div>
                <p>
                  {pick.params_b
                    ? `约 ${pick.params_b}B 参数，${pick.quant} 量化，预计占显存 ${pick.vram_gb.toFixed(1)} GB。`
                    : `${pick.quant} 量化，仓库名里看不出参数量，建议先看文件确认。`}
                  {pick.fit}。下载 {fmtCount(pick.downloads)} · 更新 {pick.updated || "未知"}。
                </p>
                <div className="facts">
                  {!!pick.vram_gb && (
                    <span>
                      显卡占用 <b>{pick.vram_gb.toFixed(1)} / {vramGB.toFixed(1)} GB</b>
                    </span>
                  )}
                  <span>
                    量化 <b>{pick.quant}</b>
                  </span>
                  <span>
                    下载 <b>{fmtCount(pick.downloads)}</b>
                  </span>
                  <span>
                    分层方式 <b>{pick.fit}</b>
                  </span>
                </div>
              </div>
              <div className="pick-act">
                <span
                  className={`tier ${
                    pick.fit === "全量上卡" ? "fast" : pick.fit === "刚好塞下" ? "ok" : pick.fit === "规模未知" ? "" : "slow"
                  }`}
                >
                  {pick.fit === "全量上卡" ? "流畅" : pick.fit === "刚好塞下" ? "够用" : pick.fit === "规模未知" ? "待确认" : "偏慢"}
                </span>
                <button className="btn primary" onClick={() => runRec(pick)}>
                  {env.models.some((m) => m.name.toLowerCase().includes(pick.name.toLowerCase().slice(0, 8))) ? "运行" : "去下载"}
                </button>
              </div>
            </article>
          ) : (
            <div className="card pad muted">正在从 HuggingFace 和魔搭拉推荐…</div>
          )}

          <div className="rlist">
            {rest.length === 0 && <div className="empty">暂无更多推荐</div>}
            {rest.map((r) => (
              <div className="rrow" key={r.repo + r.quant}>
                <div className="rn">
                  <b>{r.name}</b>
                  <div className="muted">
                    {r.kind} · {r.repo} · {r.source === "hf" ? "HuggingFace" : "魔搭"}
                  </div>
                </div>
                <div className="rd muted">{r.fit} · {r.quant}</div>
                <div className="rt">{r.vram_gb ? `${r.vram_gb.toFixed(1)}G` : "—"}</div>
                <div className="ra" style={{ display: "flex", gap: 6 }}>
                  <button
                    className="btn sm"
                    onClick={() => {
                      goDownload({ repo: r.repo, src: r.source === "ms" ? "ms" : "hf", quant: r.quant });
                      toast(`已打开 ${r.repo} 的文件列表`);
                    }}
                  >
                    查看
                  </button>
                  <button
                    className="btn primary sm"
                    onClick={() => {
                      goDownload({ repo: r.repo, src: r.source === "ms" ? "ms" : "hf", quant: r.quant, auto: true });
                      toast(`正在准备下载 ${r.repo} · ${r.quant}`);
                    }}
                  >
                    去下载
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>

        <div className="section-h">
          <h2>本机模型</h2>
          <span className="muted">{env.models.length} 个 · 共 {fmtSize(env.models.reduce((a, m) => a + m.size_mb, 0))}</span>
        </div>
        <div className="rlist">
          {env.models.slice(0, 5).map((m) => (
            <div className="rrow" key={m.path}>
              <div className="rn">
                <b>{m.name}</b>
                <div className="muted">
                  {m.kind} · {m.quant} {m.mmproj ? "· 含视觉投影" : ""}
                </div>
              </div>
              <div className="rd muted">{fmtSize(m.size_mb)}</div>
              <div className="rt">{m.dir.split("\\").slice(-1)[0]}</div>
              <div className="ra">
                <button
                  className="btn sm"
                  onClick={() => {
                    setFocusModel(m.path);
                    goto("run");
                  }}
                >
                  运行
                </button>
              </div>
            </div>
          ))}
          {env.models.length === 0 && <div className="empty">模型目录里还没有 gguf 文件</div>}
        </div>
      </section>
    </div>
  );
}
