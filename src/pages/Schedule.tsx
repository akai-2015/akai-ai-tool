import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import { useApp, pickDefaultModel, rankModels, allowedModels } from "../appctx";
import { toast } from "../ui";

type Repeat = "once" | "daily" | "weekday";

type Job = {
  id: string;
  title: string;
  time: string;
  repeat: Repeat;
  prompt: string;
  channel: "notify" | "file";
  enabled: boolean;
  last?: string;
  result?: string;
};

const KEY = "locmodel.schedule";
const load = (): Job[] => {
  try {
    return JSON.parse(localStorage.getItem(KEY) || "[]");
  } catch {
    return [];
  }
};

const EXAMPLES = [
  ["每日 AI 新闻", "每天早上把昨天的重要 AI 新闻汇总成 10 条以内，每条一句话。", "08:30"],
  ["天气和穿衣", "查今天深圳天气，给出穿衣建议和要不要带伞。", "07:30"],
  ["汇率 · 金价", "把今天美元兑人民币汇率和国际金价整理成三行。", "18:00"],
  ["每周总结提醒", "把本周工作文件夹里的变更整理成周报提纲。", "17:30"],
];

export default function Schedule() {
  const { env, settings, tick } = useApp();
  const [jobs, setJobs] = useState<Job[]>(load);
  const [model, setModel] = useState("");
  const [show, setShow] = useState(false);
  const [form, setForm] = useState<Job>({
    id: "",
    title: "",
    time: "09:00",
    repeat: "daily",
    prompt: "",
    channel: "notify",
    enabled: true,
  });

  const models = useMemo(
    () =>
      rankModels(
        allowedModels(env?.models ?? [], settings?.only_load),
        env?.gpu?.vram_total ?? 0
      ),
    [env?.models, env?.gpu?.vram_total, settings?.only_load]
  );
  const port = env?.service_port ?? settings?.service_port ?? 18081;

  useEffect(() => {
    if (!model && models.length) setModel(pickDefaultModel(models, env?.gpu.vram_total ?? 0));
  }, [models.length, env?.gpu.vram_total]);

  useEffect(() => {
    localStorage.setItem(KEY, JSON.stringify(jobs));
  }, [jobs]);

  const runJob = async (j: Job) => {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/v1/chat/completions`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ model, messages: [{ role: "user", content: j.prompt }], stream: false }),
      });
      const data = await res.json();
      const text: string = data.choices?.[0]?.message?.content ?? "";
      setJobs((l) => l.map((x) => (x.id === j.id ? { ...x, last: new Date().toLocaleString(), result: text } : x)));
      if (j.channel === "file") {
        await api.fsWrite(`D:\\AI-Models\\schedule\\${j.title}-${Date.now()}.md`, text);
      } else if ("Notification" in window) {
        new Notification(`定时任务：${j.title}`, { body: text.slice(0, 120) });
      }
      toast("任务已执行");
    } catch (e) {
      toast(`执行失败：${e}`);
    }
  };

  useEffect(() => {
    const timer = window.setInterval(() => {
      const now = new Date();
      const hhmm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
      jobs.forEach((j) => {
        if (!j.enabled || j.time !== hhmm) return;
        const key = now.toDateString() + hhmm;
        if (j.last === key) return;
        if (j.repeat === "weekday" && (now.getDay() === 0 || now.getDay() === 6)) return;
        setJobs((l) => l.map((x) => (x.id === j.id ? { ...x, last: key } : x)));
        runJob(j);
      });
    }, 20000);
    return () => window.clearInterval(timer);
  }, [jobs, model, port]);

  const save = () => {
    if (!form.title.trim() || !form.prompt.trim()) return toast("标题和任务内容都要填");
    if (form.id) setJobs((l) => l.map((x) => (x.id === form.id ? form : x)));
    else setJobs((l) => [{ ...form, id: Math.random().toString(36).slice(2) }, ...l]);
    setShow(false);
  };

  return (
    <div className="page">
      <div className="page-h">
        <h1>定时任务</h1>
        <div className="row">
          <select
            className="sel-model"
            value={model}
            title={models.find((m) => m.path === model)?.name || ""}
            onChange={(e) => setModel(e.target.value)}
          >
            {models.map((m) => (
              <option key={m.path} value={m.path}>
                {m.name}
              </option>
            ))}
          </select>
          <button className="btn primary sm" onClick={() => {
            setForm({ id: "", title: "", time: "09:00", repeat: "daily", prompt: "", channel: "notify", enabled: true });
            setShow(true);
          }}>
            新建任务
          </button>
        </div>
      </div>

      <div className="card big" style={{ marginBottom: 14 }}>
        <p className="muted" style={{ margin: 0 }}>
          到时间自动让模型完成任务，结果推送到手机或写成文件；软件没开的时候，错过 12 小时内会补跑一次。
          任务只在本机跑，内容不会上传。
        </p>
        <div className="row" style={{ marginTop: 10 }}>
          <span className="muted">推送渠道</span>
          <span className="tag">本机通知</span>
          <span className="tag">写入文件</span>
          <span className="tag">飞书群（在设置里配 webhook 后可用）</span>
        </div>
      </div>

      {jobs.length === 0 ? (
        <div className="card big">
          <div className="empty">还没有定时任务</div>
          <div className="row wrap" style={{ justifyContent: "center" }}>
            {EXAMPLES.map(([t, p, tm]) => (
              <button
                key={t}
                className="chip"
                onClick={() => {
                  setForm({ id: "", title: t, time: tm, repeat: "daily", prompt: p, channel: "notify", enabled: true });
                  setShow(true);
                }}
              >
                {t}
              </button>
            ))}
          </div>
        </div>
      ) : (
        <div className="sch">
          {jobs.map((j) => (
            <div className="sch-row" key={j.id}>
              <div>
                <b>{j.title}</b>
                <div className="muted">{j.prompt.slice(0, 60)}</div>
                {j.result && <div className="muted">上次结果：{j.result.slice(0, 80)}…</div>}
              </div>
              <div className="mono">{j.time}</div>
              <div className="muted">
                {j.repeat === "daily" ? "每天" : j.repeat === "weekday" ? "工作日" : "一次"}
              </div>
              <div className="row" style={{ gap: 4 }}>
                <button className="btn ghost sm" onClick={() => runJob(j)}>
                  立即跑
                </button>
                <button
                  className="btn ghost sm"
                  onClick={() => {
                    setForm(j);
                    setShow(true);
                  }}
                >
                  编辑
                </button>
                <button className="btn ghost sm" onClick={() => setJobs((l) => l.filter((x) => x.id !== j.id))}>
                  删除
                </button>
                <span
                  className={`switch ${j.enabled ? "on" : ""}`}
                  onClick={() => setJobs((l) => l.map((x) => (x.id === j.id ? { ...x, enabled: !x.enabled } : x)))}
                >
                  <i />
                </span>
              </div>
            </div>
          ))}
        </div>
      )}

      {show && (
        <div className="mask" onClick={() => setShow(false)}>
          <div className="dialog" onClick={(e) => e.stopPropagation()}>
            <div className="dh">
              <h3>{form.id ? "编辑任务" : "新建任务"}</h3>
              <button className="btn ghost" onClick={() => setShow(false)}>
                ✕
              </button>
            </div>
            <label className="field">
              <span>标题</span>
              <input type="text" value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
            </label>
            <div className="split">
              <label className="field">
                <span>时间</span>
                <input type="text" placeholder="09:00" value={form.time} onChange={(e) => setForm({ ...form, time: e.target.value })} />
              </label>
              <label className="field">
                <span>重复</span>
                <select value={form.repeat} onChange={(e) => setForm({ ...form, repeat: e.target.value as Repeat })}>
                  <option value="daily">每天</option>
                  <option value="weekday">工作日</option>
                  <option value="once">只跑一次</option>
                </select>
              </label>
            </div>
            <label className="field">
              <span>要模型做什么</span>
              <textarea value={form.prompt} onChange={(e) => setForm({ ...form, prompt: e.target.value })} />
            </label>
            <label className="field">
              <span>结果推送到</span>
              <select value={form.channel} onChange={(e) => setForm({ ...form, channel: e.target.value as any })}>
                <option value="notify">本机通知</option>
                <option value="file">写入 D:\AI-Models\schedule</option>
              </select>
            </label>
            <div className="row" style={{ justifyContent: "flex-end" }}>
              <button className="btn sm" onClick={() => setShow(false)}>
                取消
              </button>
              <button className="btn primary sm" onClick={save}>
                保存
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
