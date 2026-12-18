import { useEffect, useRef, useState } from "react";
import { api, type ReleaseResult } from "../api";
import { useApp, GB } from "../appctx";
import { toast } from "../ui";

const N = 60;

type Series = { name: string; color: string; data: number[]; max: number };

function Chart({ series, height = 92 }: { series: Series[]; height?: number }) {
  const ref = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const cv = ref.current;
    if (!cv) return;
    const w = cv.clientWidth * devicePixelRatio;
    const h = height * devicePixelRatio;
    cv.width = w;
    cv.height = h;
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, w, h);
    ctx.strokeStyle = "rgba(120,110,95,0.16)";
    ctx.lineWidth = 1 * devicePixelRatio;
    for (let i = 1; i <= 3; i++) {
      const y = (h / 4) * i;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
      ctx.stroke();
    }
    series.forEach((s) => {
      const max = Math.max(s.max, 1);
      const denom = Math.max(1, s.data.length - 1);
      const yOf = (v: number) => h - Math.min(v / max, 1) * (h - 4) - 2;
      ctx.beginPath();
      ctx.strokeStyle = s.color;
      ctx.lineWidth = 1.6 * devicePixelRatio;
      if (s.data.length <= 1) {
        const y = yOf(s.data[0] ?? 0);
        ctx.moveTo(0, y);
        ctx.lineTo(w, y);
        ctx.stroke();
        return;
      }
      s.data.forEach((v, i) => {
        const x = (i / denom) * w;
        const y = yOf(v);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      });
      ctx.stroke();
    });
  }, [series, height]);

  return <canvas className="spark" ref={ref} style={{ height }} />;
}

export default function Monitor() {
  const { env, tick } = useApp();
  const [hist, setHist] = useState<{ cpu: number[]; mem: number[]; gpu: number[]; vram: number[]; tps: number[] }>({
    cpu: [],
    mem: [],
    gpu: [],
    vram: [],
    tps: [],
  });
  const [releasing, setReleasing] = useState(false);

  const gpu = tick?.gpu ?? env?.gpu;
  const mem = tick?.mem ?? env?.memory;
  const cpu = tick?.cpu ?? env?.cpu;
  const models = tick?.models ?? [];
  const tps = tick?.tps_total ?? models.reduce((a, m) => a + (m.tps || 0), 0);

  useEffect(() => {
    // 每个 tick（2 秒一次）都要记一个点：以前依赖具体数值，
    // 空闲时 CPU/显卡占用不变就不采样，曲线看起来只剩几个断续小短线
    const push = (arr: number[], v: number) => [...arr, v].slice(-N);
    setHist((h) => ({
      cpu: push(h.cpu, cpu?.pct ?? 0),
      mem: push(h.mem, mem?.pct ?? 0),
      gpu: push(h.gpu, gpu?.util ?? 0),
      vram: push(h.vram, gpu?.vram_total ? (gpu.vram_used / gpu.vram_total) * 100 : 0),
      tps: push(h.tps, tps),
    }));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tick]);

  const release = async () => {
    setReleasing(true);
    try {
      const r: ReleaseResult = await api.releaseResources();
      toast(
        `已释放 ${(r.freed_mb / 1024).toFixed(1)} GB：卸载 ${r.unloaded.length} 个模型${
          r.ollama_stopped.length ? "，暂停 " + r.ollama_stopped.length + " 个 Ollama 模型" : ""
        }`
      );
    } catch (e) {
      toast(String(e));
    }
    setReleasing(false);
  };

  return (
    <div className="page">
      <div className="page-h">
        <h1>系统监测</h1>
        <div className="row">
          <span className="muted">每 2 秒刷新，曲线最近 2 分钟，只读</span>
          <button className="btn sm" onClick={release} disabled={releasing}>
            {releasing ? "清理中…" : "释放显存"}
          </button>
        </div>
      </div>

      <div className="mon-grid">
        <div className="gauge">
          <div className="l">
            <span>处理器</span>
            <span>{cpu?.threads ?? 0} 线程</span>
          </div>
          <div className="v">
            {Math.round(cpu?.pct ?? 0)}
            <small>%</small>
          </div>
          <Chart series={[{ name: "cpu", color: "#e47755", data: hist.cpu, max: 100 }]} height={40} />
        </div>

        <div className="gauge">
          <div className="l">
            <span>内存</span>
            <span>
              {GB(mem?.used_mb ?? 0).toFixed(1)} / {GB(mem?.total_mb ?? 0).toFixed(0)} GB
            </span>
          </div>
          <div className="v">
            {Math.round(mem?.pct ?? 0)}
            <small>%</small>
          </div>
          <Chart series={[{ name: "mem", color: "#5b7fa6", data: hist.mem, max: 100 }]} height={40} />
        </div>

        <div className="gauge">
          <div className="l">
            <span>显卡</span>
            <span>
              {gpu?.temp ?? 0}℃ · {Math.round(gpu?.power ?? 0)}/{Math.round(gpu?.power_limit ?? 0)}W
            </span>
          </div>
          <div className="v">
            {gpu?.util ?? 0}
            <small>%</small>
          </div>
          <Chart series={[{ name: "gpu", color: "#57977b", data: hist.gpu, max: 100 }]} height={40} />
        </div>

        <div className="gauge">
          <div className="l">
            <span>显存</span>
            <span>
              {GB(gpu?.vram_used ?? 0).toFixed(1)} / {GB(gpu?.vram_total ?? 0).toFixed(0)} GB
            </span>
          </div>
          <div className="v">
            {Math.round(hist.vram[hist.vram.length - 1] ?? 0)}
            <small>%</small>
          </div>
          <Chart series={[{ name: "vram", color: "#c58b3d", data: hist.vram, max: 100 }]} height={40} />
        </div>
      </div>

      <div className="card big" style={{ marginTop: 14 }}>
        <div className="spread" style={{ marginBottom: 6 }}>
          <h2>模型速度</h2>
          <span className="mono" style={{ fontSize: 18 }}>
            {Math.round(tps)} <span className="muted">tok/s</span>
          </span>
        </div>
        <Chart
          series={[{ name: "tps", color: "#e47755", data: hist.tps, max: Math.max(60, ...hist.tps) }]}
          height={110}
        />
        <div className="muted">速度按每个模型 /slots 里已解码 token 的增量实时计算，切换模型会重新起算。</div>
      </div>

      <div className="card big" style={{ marginTop: 14 }}>
        <div className="spread">
          <h2>模型进程</h2>
          <button className="btn sm" onClick={release} disabled={releasing}>
            一键清理
          </button>
        </div>
        <div className="rlist" style={{ marginTop: 10 }}>
          {models
            .filter((m) => m.status === "loaded")
            .map((m) => (
            <div className="rrow" key={m.id} style={{ gridTemplateColumns: "1fr 110px 110px auto" }}>
              <div className="rn">
                <b>{m.id.split("\\").slice(-1)[0]}</b>
                <div className="muted">{m.id}</div>
              </div>
              <div className="rt">{m.status === "loaded" ? "已加载" : "空闲"}</div>
              <div className="rt">{Math.round(m.tps)} tok/s</div>
              <button className="btn ghost sm" onClick={() => api.unloadModel(m.id)}>
                卸载
              </button>
            </div>
          ))}
          {models.filter((m) => m.status === "loaded").length === 0 && (
            <div className="empty">没有模型进程。启动「运行」页的服务并加载模型后，这里会显示每个模型的显存与速度。</div>
          )}
        </div>
      </div>
    </div>
  );
}
