import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import {
  choosePackFile,
  getLauncherStatus,
  inspectPack,
  isTauriRuntime,
  launchGame,
  prepareGame,
  subscribeToLauncherEvents,
  type LauncherStatus,
  type LoaderKind,
  type PackFormat,
  type PackInspection,
  type StageKind,
  type StageLevel,
  type StagePayload,
} from "./api";
import brandIcon from "../docs/icon-concepts/mossbridge-icon-white.svg";

const SETTINGS_KEY = "mossbridge-settings";
const LEGACY_SETTINGS_KEY = "mc-launcher-settings";
const DEFAULT_SETTINGS = {
  username: "Player",
  memoryMb: 2048,
  server: "",
};

type Settings = typeof DEFAULT_SETTINGS;
type BusyState = "preparing" | "launching" | null;
type GamePhase = "idle" | "checking" | "launching" | "running";

interface ActivityEntry {
  id: number;
  time: string;
  stage: StageKind;
  message: string;
  level: StageLevel;
}

const STAGE_LABELS: Record<StageKind, string> = {
  checking: "环境检查",
  downloading: "下载依赖",
  preparing: "准备客户端",
  launching: "启动进程",
  running: "游戏运行",
  exited: "进程退出",
  error: "发生错误",
};

function loadSettings(): Settings {
  try {
    const raw =
      localStorage.getItem(SETTINGS_KEY) ??
      localStorage.getItem(LEGACY_SETTINGS_KEY);
    if (!raw) {
      return DEFAULT_SETTINGS;
    }

    const saved = JSON.parse(raw) as Partial<Settings>;
    return {
      username:
        typeof saved.username === "string"
          ? saved.username.slice(0, 16)
          : DEFAULT_SETTINGS.username,
      memoryMb:
        typeof saved.memoryMb === "number" &&
        Number.isFinite(saved.memoryMb)
          ? Math.min(16384, Math.max(512, saved.memoryMb))
          : DEFAULT_SETTINGS.memoryMb,
      server:
        typeof saved.server === "string"
          ? saved.server
          : DEFAULT_SETTINGS.server,
    };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

function currentTime(): string {
  return new Intl.DateTimeFormat("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  }).format(new Date());
}

function errorMessage(error: unknown): string {
  if (typeof error === "string") {
    return error;
  }
  if (error instanceof Error) {
    return error.message;
  }
  return "发生未知错误";
}

function shortPath(path: string | null): string {
  if (!path) {
    return "尚未找到";
  }
  if (path.length <= 48) {
    return path;
  }
  return `…${path.slice(-46)}`;
}

function phaseFromStage(stage: StageKind): GamePhase | null {
  if (stage === "running") {
    return "running";
  }
  if (stage === "exited" || stage === "error") {
    return "idle";
  }
  if (
    stage === "checking" ||
    stage === "downloading" ||
    stage === "preparing"
  ) {
    return "checking";
  }
  if (stage === "launching") {
    return "launching";
  }
  return null;
}

export default function App() {
  const tauriRuntime = isTauriRuntime();
  const nextActivityId = useRef(1);
  const [status, setStatus] = useState<LauncherStatus | null>(null);
  const [settings, setSettings] = useState<Settings>(loadSettings);
  const [activities, setActivities] = useState<ActivityEntry[]>([]);
  const [busy, setBusy] = useState<BusyState>(null);
  const [phase, setPhase] = useState<GamePhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [pid, setPid] = useState<number | null>(null);
  const [packBusy, setPackBusy] = useState(false);
  const [packInspection, setPackInspection] = useState<PackInspection | null>(
    null,
  );
  const closePackInspection = useCallback(() => setPackInspection(null), []);

  const pushActivity = useCallback(
    (stage: StageKind, message: string, level: StageLevel = "info") => {
      const entry: ActivityEntry = {
        id: nextActivityId.current++,
        time: currentTime(),
        stage,
        message,
        level,
      };
      setActivities((current) => [entry, ...current].slice(0, 12));
    },
    [],
  );

  useEffect(() => {
    let cancelled = false;

    getLauncherStatus()
      .then((nextStatus) => {
        if (cancelled) {
          return;
        }
        setStatus(nextStatus);
        if (!tauriRuntime) {
          pushActivity(
            "checking",
            "当前为浏览器预览模式，桌面启动功能不可用",
            "warning",
          );
        }
      })
      .catch((reason) => {
        if (!cancelled) {
          setError(errorMessage(reason));
        }
      });

    return () => {
      cancelled = true;
    };
  }, [pushActivity, tauriRuntime]);

  useEffect(() => {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
  }, [settings]);

  useEffect(() => {
    let disposed = false;
    let unsubscribe: (() => void) | undefined;

    subscribeToLauncherEvents({
      onStage: (payload: StagePayload) => {
        pushActivity(payload.stage, payload.message, payload.level);
        const nextPhase = phaseFromStage(payload.stage);
        if (nextPhase) {
          setPhase(nextPhase);
        }
        if (payload.stage === "error") {
          setError(payload.message);
        }
      },
      onExited: (payload) => {
        setPhase("idle");
        setBusy(null);
        setPid(null);
        pushActivity(
          "exited",
          payload.success
            ? "Minecraft 已正常退出"
            : `Minecraft 异常退出，代码 ${payload.code ?? "未知"}`,
          payload.success ? "success" : "warning",
        );
      },
    })
      .then((cleanup) => {
        if (disposed) {
          cleanup();
        } else {
          unsubscribe = cleanup;
        }
      })
      .catch((reason) => {
        if (!disposed) {
          setError(errorMessage(reason));
        }
      });

    return () => {
      disposed = true;
      unsubscribe?.();
    };
  }, [pushActivity]);

  const handlePrepare = async () => {
    if (!tauriRuntime || busy || phase !== "idle") {
      return;
    }

    setBusy("preparing");
    setError(null);
    pushActivity("checking", "正在检查 Minecraft 与运行环境");

    try {
      const result = await prepareGame();
      setReady(result.installed);
      setStatus((current) =>
        current ? { ...current, dataRoot: result.dataRoot } : current,
      );
      pushActivity(
        "preparing",
        `Minecraft ${result.version} 已准备完成`,
        "success",
      );
    } catch (reason) {
      const message = errorMessage(reason);
      setError(message);
      pushActivity("error", message, "error");
    } finally {
      setBusy(null);
      setPhase("idle");
    }
  };

  const handleInspectPack = async () => {
    if (!tauriRuntime || packBusy) {
      return;
    }

    setPackBusy(true);
    setError(null);

    try {
      const path = await choosePackFile();
      if (!path) {
        return;
      }

      const inspection = await inspectPack(path);
      setPackInspection(inspection);
      pushActivity(
        "checking",
        `已识别整合包：${inspection.name} ${inspection.version}`,
        "success",
      );
    } catch (reason) {
      const message = errorMessage(reason);
      setError(message);
      pushActivity("error", message, "error");
    } finally {
      setPackBusy(false);
    }
  };

  const handleLaunch = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!tauriRuntime || busy || phase !== "idle") {
      return;
    }

    const username = settings.username.trim();
    if (!username) {
      setError("请输入游戏用户名");
      return;
    }

    setBusy("launching");
    setPhase("checking");
    setError(null);
    setReady(false);
    pushActivity("checking", `正在为 ${username} 准备游戏环境`);

    try {
      const result = await launchGame({
        username,
        memoryMb: Math.min(16384, Math.max(512, settings.memoryMb)),
        server: settings.server.trim() || null,
        width: 1280,
        height: 720,
      });
      setPid(result.pid);
      setPhase("launching");
      pushActivity(
        "launching",
        `Minecraft 进程已创建，PID ${result.pid}`,
        "success",
      );
    } catch (reason) {
      const message = errorMessage(reason);
      setError(message);
      setPhase("idle");
      pushActivity("error", message, "error");
    } finally {
      setBusy(null);
    }
  };

  const javaAvailable = Boolean(status?.javaPath);
  const isRunning = phase === "running";
  const launchDisabled =
    !tauriRuntime ||
    !status ||
    !javaAvailable ||
    busy !== null ||
    phase !== "idle" ||
    !settings.username.trim();

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <div className="brand-mark" aria-hidden="true">
            <img src={brandIcon} alt="" />
          </div>
          <div>
            <div className="brand-name">Mossbridge</div>
            <div className="brand-caption">通向朋友的小世界</div>
          </div>
        </div>

        <div className="runtime-status" aria-label="运行环境状态">
          <StatusPill
            tone={!status ? "neutral" : javaAvailable ? "success" : "warning"}
            label={
              !status
                ? "正在检测"
                : javaAvailable
                  ? `Java ${status.javaVersion ?? "就绪"}`
                  : "Java 未找到"
            }
          />
          <StatusPill tone="neutral" label={`MC ${status?.gameVersion ?? "1.21.1"}`} />
          <StatusPill
            tone={tauriRuntime ? "success" : "warning"}
            label={tauriRuntime ? "桌面模式" : "浏览器预览"}
          />
        </div>
      </header>

      <main className="dashboard" aria-busy={busy !== null}>
        <section className="panel hero-panel">
          <div className="hero-copy">
            <div className="eyebrow">
              <span className="eyebrow-line" />
              PRIVATE SERVER
            </div>
            <h1>好友服务器</h1>
            <p className="hero-description">
              检查环境，选好内存，一键进入我们的小世界。
            </p>
          </div>

          <div className="version-row" aria-label="客户端信息">
            <InfoChip label="Minecraft" value={status?.gameVersion ?? "1.21.1"} />
            <InfoChip label="加载器" value="Vanilla" />
            <InfoChip
              label="状态"
              value={
                isRunning
                  ? "游戏运行中"
                  : ready
                    ? "客户端已就绪"
                    : "等待启动"
              }
              accent={isRunning || ready}
            />
          </div>

          <form className="launch-form" onSubmit={handleLaunch}>
            <div className="launch-actions">
              <button
                className="button button-primary"
                type="submit"
                disabled={launchDisabled}
              >
                {busy === "launching" || phase === "launching" ? (
                  <>
                    <Spinner />
                    正在启动
                  </>
                ) : isRunning ? (
                  <>
                    <Spinner />
                    游戏运行中
                  </>
                ) : (
                  <>
                    <PlayIcon />
                    启动游戏
                  </>
                )}
              </button>

              <button
                className="button button-secondary"
                type="button"
                onClick={handlePrepare}
                disabled={
                  !tauriRuntime || busy !== null || phase !== "idle"
                }
              >
                {busy === "preparing" ? (
                  <>
                    <Spinner />
                    正在检查
                  </>
                ) : (
                  <>
                    <DownloadIcon />
                    检查并安装
                  </>
                )}
              </button>

              <button
                className="button button-secondary"
                type="button"
                onClick={handleInspectPack}
                disabled={!tauriRuntime || packBusy}
              >
                {packBusy ? (
                  <>
                    <Spinner />
                    正在识别
                  </>
                ) : (
                  <>
                    <PackageIcon />
                    识别整合包
                  </>
                )}
              </button>
            </div>

            {!javaAvailable && status && (
              <div className="inline-notice">
                <WarningIcon />
                <span>
                  未检测到 Java 21。可配置 JAVA_HOME，或把 JRE 放到
                  数据目录的 runtime 文件夹。
                </span>
              </div>
            )}

            {error && (
              <div className="error-banner launch-error" role="alert">
                <WarningIcon />
                <span>{error}</span>
                <button
                  type="button"
                  aria-label="关闭错误提示"
                  onClick={() => setError(null)}
                >
                  ×
                </button>
              </div>
            )}
          </form>

          <div className="quick-facts">
            <Fact
              icon={<FolderIcon />}
              label="数据目录"
              value={shortPath(status?.dataRoot ?? null)}
              title={status?.dataRoot}
            />
            <Fact
              icon={<JavaIcon />}
              label="Java 路径"
              value={shortPath(status?.javaPath ?? null)}
              title={status?.javaPath ?? undefined}
            />
            <Fact
              icon={<TerminalIcon />}
              label="进程"
              value={pid ? `PID ${pid}` : "尚未启动"}
            />
          </div>
        </section>

        <aside className="side-column">
          <section className="panel settings-panel">
            <SectionHeading
              title="启动设置"
              caption="修改后自动保存"
              icon={<SlidersIcon />}
            />

            <div className="settings-grid">
              <label className="field">
                <span>游戏用户名</span>
                <input
                  type="text"
                  value={settings.username}
                  maxLength={16}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) =>
                    setSettings((current) => ({
                      ...current,
                      username: event.target.value,
                    }))
                  }
                />
              </label>

              <label className="field server-field">
                <span>自动进服地址</span>
                <input
                  type="text"
                  value={settings.server}
                  placeholder="play.example.com:25565"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) =>
                    setSettings((current) => ({
                      ...current,
                      server: event.target.value,
                    }))
                  }
                />
              </label>
            </div>

            <div className="memory-field">
              <div className="memory-heading">
                <label htmlFor="memory-allocation">内存分配</label>
                <output htmlFor="memory-allocation">
                  {settings.memoryMb} MB
                </output>
              </div>
              <input
                id="memory-allocation"
                type="range"
                min={512}
                max={8192}
                step={512}
                value={settings.memoryMb}
                aria-valuetext={`${settings.memoryMb} MB`}
                onChange={(event) =>
                  setSettings((current) => ({
                    ...current,
                    memoryMb: Number(event.target.value),
                  }))
                }
              />
              <div className="range-labels">
                <span>512 MB</span>
                <span>推荐 2048 MB</span>
                <span>8192 MB</span>
              </div>
            </div>
          </section>

          <section className="panel activity-panel">
            <SectionHeading
              title="运行记录"
              caption={busy ? "处理中" : "最近 12 条"}
              icon={<ActivityIcon />}
              action={busy ? <span className="live-dot" /> : null}
            />

            <div className="activity-list" aria-live="polite">
              {activities.length === 0 ? (
                <div className="empty-state">
                  <div className="empty-mark" />
                  <span>点击“启动游戏”后，这里会显示下载与启动进度</span>
                </div>
              ) : (
                activities.map((activity) => (
                  <div
                    className={`activity-item activity-${activity.level}`}
                    key={activity.id}
                  >
                    <span className="activity-dot" />
                    <div className="activity-copy">
                      <div className="activity-meta">
                        <span>{STAGE_LABELS[activity.stage]}</span>
                        <time>{activity.time}</time>
                      </div>
                      <p>{activity.message}</p>
                    </div>
                  </div>
                ))
              )}
            </div>
          </section>
        </aside>
      </main>

      {packInspection && (
        <PackDialog
          inspection={packInspection}
          onClose={closePackInspection}
        />
      )}

      <footer className="footer">
        <span>
          Mossbridge {status?.launcherVersion ?? "0.1.0"} · 非官方私人服务器客户端
        </span>
        <span>Minecraft 是 Mojang Studios 的商标，本项目与其无隶属关系。</span>
      </footer>
    </div>
  );
}

const FORMAT_LABELS: Record<PackFormat, string> = {
  modrinth: "Modrinth .mrpack",
};

const LOADER_LABELS: Record<LoaderKind, string> = {
  vanilla: "Vanilla",
  fabric: "Fabric",
  quilt: "Quilt",
  forge: "Forge",
  neoForge: "NeoForge",
};

function PackDialog({
  inspection,
  onClose,
}: {
  inspection: PackInspection;
  onClose: () => void;
}) {
  const closeButtonRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    closeButtonRef.current?.focus();

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);

    return () => {
      document.body.style.overflow = previousOverflow;
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [onClose]);

  const loader = inspection.loader
    ? `${LOADER_LABELS[inspection.loader.kind]} ${inspection.loader.version}`
    : "Vanilla";
  const confidence = Math.round(inspection.confidence * 100);
  const missing = inspection.missing.map((item) =>
    item === "dependencies.minecraft" ? "Minecraft 版本" : item,
  );

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <section
        className="pack-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="pack-dialog-title"
        aria-describedby="pack-dialog-description"
      >
        <header className="pack-dialog-header">
          <div>
            <span className="pack-format-badge">
              {FORMAT_LABELS[inspection.format]}
            </span>
            <h2 id="pack-dialog-title">{inspection.name}</h2>
            <p>
              {inspection.version} · {inspection.fileName}
            </p>
          </div>
          <button
            ref={closeButtonRef}
            className="pack-dialog-close"
            type="button"
            aria-label="关闭整合包识别结果"
            onClick={onClose}
          >
            ×
          </button>
        </header>

        <div className="pack-confidence">
          <span className="pack-confidence-mark" />
          已识别
          <span>{confidence}% 置信度</span>
        </div>

        <dl className="pack-stats">
          <PackMetric
            label="Minecraft"
            value={inspection.gameVersion ?? "未声明"}
          />
          <PackMetric label="加载器" value={loader} />
          <PackMetric
            label="远程文件"
            value={`${inspection.fileCount} 个 · ${formatBytes(
              inspection.totalDownloadBytes,
            )}`}
          />
          <PackMetric
            label="客户端可用"
            value={`${inspection.clientFileCount} / ${inspection.fileCount}`}
          />
          <PackMetric
            label="哈希校验"
            value={`${inspection.hashedFileCount} / ${inspection.fileCount}`}
          />
          <PackMetric
            label="覆盖文件"
            value={`${inspection.overrideCount} 个`}
          />
        </dl>

        <div className="pack-source-row">
          <span>下载源</span>
          <strong title={inspection.downloadHosts.join(", ")}>
            {inspection.downloadHosts.length > 0
              ? inspection.downloadHosts.join(", ")
              : "无远程下载"}
          </strong>
        </div>

        {missing.length > 0 && (
          <div className="pack-missing">
            <span>待确认</span>
            <p>{missing.join("、")}</p>
          </div>
        )}

        {inspection.warnings.length > 0 && (
          <div className="pack-warnings">
            <div className="pack-warnings-title">
              <WarningIcon />
              识别提示
            </div>
            <ul>
              {inspection.warnings.map((warning) => (
                <li key={warning}>{warning}</li>
              ))}
            </ul>
          </div>
        )}

        <footer className="pack-dialog-footer">
          <p id="pack-dialog-description">
            当前只完成包体识别，尚未安装到游戏实例。识别过程只读取 ZIP
            清单，不执行包内文件。
          </p>
          <button
            className="button button-primary"
            type="button"
            onClick={onClose}
          >
            完成
          </button>
        </footer>
      </section>
    </div>
  );
}

function PackMetric({ label, value }: { label: string; value: string }) {
  return (
    <div className="pack-stat">
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  );
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }

  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }

  const digits = value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[unitIndex]}`;
}

function StatusPill({
  tone,
  label,
}: {
  tone: "success" | "warning" | "neutral";
  label: string;
}) {
  return (
    <span className={`status-pill status-${tone}`}>
      <span className="status-dot" />
      {label}
    </span>
  );
}

function InfoChip({
  label,
  value,
  accent = false,
}: {
  label: string;
  value: string;
  accent?: boolean;
}) {
  return (
    <span className={`info-chip${accent ? " info-chip-accent" : ""}`}>
      <span>{label}</span>
      <strong>{value}</strong>
    </span>
  );
}

function SectionHeading({
  title,
  caption,
  icon,
  action,
}: {
  title: string;
  caption: string;
  icon: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="section-heading">
      <div className="section-title">
        <span className="section-icon">{icon}</span>
        <div>
          <h2>{title}</h2>
          <p>{caption}</p>
        </div>
      </div>
      {action}
    </div>
  );
}

function Fact({
  icon,
  label,
  value,
  title,
}: {
  icon: ReactNode;
  label: string;
  value: string;
  title?: string;
}) {
  return (
    <div className="fact" title={title}>
      <span className="fact-icon">{icon}</span>
      <div>
        <span>{label}</span>
        <strong>{value}</strong>
      </div>
    </div>
  );
}

function Spinner() {
  return <span className="spinner" aria-hidden="true" />;
}

function PlayIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M8 5.5v13l10-6.5L8 5.5Z" />
    </svg>
  );
}

function DownloadIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M12 3v11m0 0 4-4m-4 4-4-4M5 17v3h14v-3" />
    </svg>
  );
}

function PackageIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="m4 7 8-4 8 4-8 4-8-4Z" />
      <path d="M4 7v10l8 4 8-4V7M12 11v10" />
    </svg>
  );
}

function WarningIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M12 4 3.5 19h17L12 4Z" />
      <path d="M12 9v4.5M12 16.5v.1" />
    </svg>
  );
}

function FolderIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3.5 7.5h6l2-2h9v13h-17v-11Z" />
    </svg>
  );
}

function JavaIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M8 4c2 2-2 3 0 5s-1 3 1 4M13 3c2 2.5-1 4 0 6s-1 3 1 5" />
      <path d="M6 15.5c3 1 8.5 1 12 0M8 18c2.5.7 6 .7 8 0M10 20c1.5.4 3.5.4 5 0" />
    </svg>
  );
}

function TerminalIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="m5 7 4 4-4 4M11 16h7" />
    </svg>
  );
}

function SlidersIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M4 7h9M16 7h4M4 17h4M11 17h9M13 4v6M8 14v6" />
    </svg>
  );
}

function ActivityIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 12h4l2.5-6 4 12 2-6H21" />
    </svg>
  );
}
