import { useCallback, useEffect, useState } from "react";
import { api, events, dlBusy, dlPaused, type DownloadEvt, type EnvReport, type Settings as S, type Tick, type UpdateInfo } from "./api";
import { AppCtx, type DlIntent, type PageId } from "./appctx";
import { Icon, I, toast, poll } from "./ui";
import Overview from "./pages/Overview";
import Models from "./pages/Models";
import Run from "./pages/Run";
import Chat from "./pages/Chat";
import Agent from "./pages/Agent";
import Schedule from "./pages/Schedule";
import Procs from "./pages/Procs";
import Monitor from "./pages/Monitor";
import Logs from "./pages/Logs";
import SettingsPage from "./pages/Settings";

const GROUPS: { title: string; items: { id: PageId; label: string; icon: string }[] }[] = [
  {
    title: "工作台",
    items: [
      { id: "overview", label: "概览", icon: I.overview },
      { id: "models", label: "模型", icon: I.models },
      { id: "run", label: "运行", icon: I.run },
    ],
  },
  {
    title: "使用",
    items: [
      { id: "chat", label: "对话", icon: I.chat },
      { id: "agent", label: "Agent", icon: I.agent },
      { id: "schedule", label: "定时", icon: I.schedule },
    ],
  },
  {
    title: "系统",
    items: [
      { id: "procs", label: "占用", icon: I.procs },
      { id: "monitor", label: "监测", icon: I.monitor },
      { id: "logs", label: "日志", icon: I.log },
      { id: "settings", label: "设置", icon: I.settings },
    ],
  },
];

export default function App() {
  const [page, setPage] = useState<PageId>("overview");
  const [env, setEnv] = useState<EnvReport | null>(null);
  const [settings, setSettings] = useState<S | null>(null);
  const [tick, setTick] = useState<Tick | null>(null);
  const [mini, setMini] = useState(false);
  const [upd, setUpd] = useState<UpdateInfo | null>(null);
  const [focusModel, setFocusModel] = useState("");
  const [dlIntent, setDlIntent] = useState<DlIntent | null>(null);
  const [cleaning, setCleaning] = useState(false);
  const [dls, setDls] = useState<Record<string, DownloadEvt>>({});

  // 全局下载监听：不管当前在哪一页，右下角都能看到进度
  useEffect(() => {
    const un = events.onDownload((p) => {
      setDls((d) => ({ ...d, [p.key]: { ...p, msg: p.msg || d[p.key]?.msg || p.path } }));
      if (p.status === "完成" || p.status === "失败") {
        window.setTimeout(() => {
          setDls((x) => {
            const y = { ...x };
            delete y[p.key];
            return y;
          });
        }, 6000);
      }
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  const refresh = useCallback(async () => {
    try {
      setEnv(await api.envReport());
    } catch (e) {
      toast(String(e));
    }
  }, []);

  useEffect(() => {
    api.getSettings().then(setSettings).catch(() => {});
    refresh();
    api
      .checkUpdates()
      .then(setUpd)
      .catch(() => {});
    const unTick = events.onTick(setTick);
    const stop = poll(refresh, 30000);
    return () => {
      unTick.then((f) => f());
      stop();
    };
  }, []);

  useEffect(() => {
    try {
      const ui = JSON.parse(localStorage.getItem("locmodel.ui") || "{}");
      document.documentElement.dataset.theme = ui.theme ?? "light";
      if (ui.font) document.documentElement.style.fontSize = `${ui.font}%`;
    } catch {}
  }, []);

  const save = async (s: S) => {
    await api.saveSettings(s);
    setSettings(s);
    await refresh();
  };

  const cleanup = async () => {
    setCleaning(true);
    try {
      const r = await api.releaseResources();
      toast(`已释放 ${(r.freed_mb / 1024).toFixed(1)} GB 显存`);
      await refresh();
    } catch (e) {
      toast(String(e));
    }
    setCleaning(false);
  };

  const goDownload = (r: Omit<DlIntent, "t">) => {
    setDlIntent({ ...r, t: Date.now() });
    setPage("models");
  };

  const gpu = tick?.gpu ?? env?.gpu;  const mem = tick?.mem ?? env?.memory;
  const cpu = tick?.cpu ?? env?.cpu;
  const tps = tick?.tps_total ?? (tick?.models ?? []).reduce((a, m) => a + (m.tps || 0), 0);
  const running = tick?.service.running ?? env?.service_running ?? false;

  const vramPct = gpu?.vram_total ? Math.min(100, (gpu.vram_used / gpu.vram_total) * 100) : 0;
  const memPct = Math.min(100, mem?.pct ?? 0);

  const body = () => {
    switch (page) {
      case "overview":
        return <Overview />;
      case "models":
        return <Models />;
      case "run":
        return <Run />;
      case "chat":
        return <Chat />;
      case "agent":
        return <Agent />;
      case "schedule":
        return <Schedule />;
      case "procs":
        return <Procs />;
      case "monitor":
        return <Monitor />;
      case "logs":
        return <Logs />;
      case "settings":
        return <SettingsPage />;
    }
  };

  const navBtn = (n: { id: PageId; label: string; icon: string }) => (
    <button key={n.id} className={page === n.id ? "on" : ""} onClick={() => setPage(n.id)} title={n.label}>
      <Icon d={n.icon} />
      <span className="lbl">{n.label}</span>
      {n.id === "run" && <span className={`run-dot ${running ? "on" : ""}`} />}
    </button>
  );

  const dock = Object.values(dls).filter((d) => dlBusy(d.status) || dlPaused(d.status));

  return (
    <AppCtx.Provider
      value={{ env, settings, tick, save, refresh, goto: setPage, focusModel, setFocusModel, dlIntent, goDownload }}
    >
      <div id="app">
        <aside className={`side ${mini ? "mini" : ""}`}>
          <div className="brand">
            <span className="brand-mark">
              <i className="c-gpu" />
              <i className="c-ram" />
              <i className="c-disk" />
            </span>
            <div className="brand-txt">
              <b>阿凯AI工具</b>
              <span>本地模型台</span>
            </div>
          </div>

          <nav className="nav">
            {GROUPS.map((g) => (
              <div className="nav-group" key={g.title}>
                <div className="nav-title">{g.title}</div>
                {g.items.map(navBtn)}
              </div>
            ))}
          </nav>

          <div className="res-card">
            <div className="res-h">
              <span>本机资源</span>
              <button className="live" onClick={() => setPage("monitor")} title="实时数据，点击查看监测">
                <i /> 实时
              </button>
            </div>

            <div className="res-row">
              <span className="k">显存</span>
              <span className="v">
                {((gpu?.vram_used ?? 0) / 1024).toFixed(1)}
                <em>/{((gpu?.vram_total ?? 0) / 1024).toFixed(0)}G</em>
              </span>
            </div>
            <div className="bar">
              <i style={{ width: `${vramPct}%` }} />
            </div>

            <div className="res-row">
              <span className="k">内存</span>
              <span className="v">
                {((mem?.used_mb ?? 0) / 1024).toFixed(0)}
                <em>/{((mem?.total_mb ?? 0) / 1024).toFixed(0)}G</em>
              </span>
            </div>
            <div className="bar blue">
              <i style={{ width: `${memPct}%` }} />
            </div>

            <div className="res-row">
              <span className="k">CPU</span>
              <span className="v">{Math.round(cpu?.pct ?? 0)}%</span>
            </div>
            <div className="bar green">
              <i style={{ width: `${Math.min(100, cpu?.pct ?? 0)}%` }} />
            </div>

            <div className="res-row speed">
              <span className="k">模型速度</span>
              <span className="v" style={{ color: tps > 0 ? "var(--fast)" : undefined }}>
                {tps > 0 ? `${Math.round(tps)} tok/s` : "空闲"}
              </span>
            </div>

            <button className="btn sm clean" onClick={cleanup} disabled={cleaning}>
              {cleaning ? "清理中…" : "一键清理 · 给模型让步"}
            </button>
          </div>

          <div className="side-foot">
            <button
              title="检查更新"
              onClick={() => setPage("settings")}
              style={{
                color: upd?.llama_has_update || upd?.app_has_update ? "var(--clay-btn)" : undefined,
              }}
            >
              {upd?.llama_has_update || upd?.app_has_update ? "有更新" : `v${env?.app_version ?? "1.0.0"}`}
            </button>
            <button
              title="全屏"
              onClick={() => {
                const d = document.documentElement;
                if (document.fullscreenElement) document.exitFullscreen();
                else d.requestFullscreen?.();
              }}
            >
              <Icon d={I.expand} size={14} />
            </button>
            <button title="收起侧栏" onClick={() => setMini((v) => !v)}>
              <Icon d={I.collapse} size={14} />
            </button>
          </div>
        </aside>

        <main className="main">{body()}</main>

        {dock.length > 0 && (
          <div className="dldock">
            <div className="dldock-h">
              <b>正在下载 {dock.length}</b>
              <button className="btn ghost sm" onClick={() => setPage("models")}>
                查看全部
              </button>
            </div>
            {dock.map((d) => (
              <div className="dldock-row" key={d.key}>
                <div className="nm" title={d.msg}>
                  {d.msg.split(/[\\/]/).slice(-1)[0] || d.key}
                </div>
                <div className="progress">
                  <i style={{ width: `${Math.max(1, d.pct)}%` }} />
                </div>
                <div className="sp">
                  {dlPaused(d.status)
                    ? "已暂停 · 保留断点"
                    : d.status === "连接中" || d.status === "续传中"
                    ? `${d.status}…`
                    : `${d.pct.toFixed(0)}% · ${(d.speed / 1024 / 1024).toFixed(1)} MB/s`}
                  <button className="btn ghost sm" onClick={() => api.cancelDownload(d.key)}>
                    {dlPaused(d.status) ? "移除" : "取消"}
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
        <div id="toast" />
      </div>
    </AppCtx.Provider>
  );
}
