import type { FormEvent } from "react";
import type { LauncherController } from "../hooks/useLauncherState";
import { STAGE_LABELS } from "../hooks/useLauncherState";
import {
  formatBytes,
  formatMemoryMb,
  LOADER_LABELS,
  shortPath,
} from "../lib/format";
import {
  recommendedMemoryRangeMb,
  resolveMemoryMb,
} from "../lib/settings";
import {
  ActivityIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  DownloadIcon,
  FolderIcon,
  GlobeIcon,
  JavaIcon,
  MemoryIcon,
  PlayIcon,
  RefreshIcon,
  TerminalIcon,
} from "../components/Icons";
import {
  EmptyState,
  KeyValueList,
  Notice,
  SectionCard,
  Skeleton,
  StatusBadge,
  type Tone,
} from "../components/Primitives";
import { JavaInstallProgressView } from "../components/JavaInstallProgress";
import { Spinner } from "../components/Icons";
import type { PageId } from "../types";

function serverTone(phase: LauncherController["serverStatus"]["phase"]): Tone {
  switch (phase) {
    case "online":
      return "success";
    case "offline":
      return "danger";
    case "loading":
      return "info";
    default:
      return "neutral";
  }
}

function syncTone(phase: LauncherController["serverSync"]["phase"]): Tone {
  switch (phase) {
    case "current":
      return "success";
    case "update":
      return "warning";
    case "error":
      return "danger";
    case "probing":
      return "info";
    default:
      return "neutral";
  }
}

export function OverviewPage({
  controller,
  onNavigate,
}: {
  controller: LauncherController;
  onNavigate: (page: PageId) => void;
}) {
  const {
    tauriRuntime,
    status,
    activeInstance,
    settings,
    updateSettings,
    serverStatus,
    serverSync,
    busy,
    phase,
    pid,
    error,
    clearError,
    handleLaunch,
    handleSync,
    handleInstallJava,
    refreshServerStatus,
    refreshServerSync,
    javaInstallProgress,
    javaInstallError,
    serverAddressPending,
    activities,
    systemMemory,
    derived,
  } = controller;

  const minecraftVersion =
    serverSync.data?.minecraft ??
    activeInstance?.minecraftVersion ??
    status?.gameVersion ??
    "1.21.1";
  const loader = serverSync.data?.loader ?? activeInstance?.loader ?? null;
  const loaderLabel = loader
    ? `${LOADER_LABELS[loader.kind]} ${loader.version}`
    : "Vanilla";
  const autoJoin = serverSync.data?.autoJoin ?? activeInstance?.autoJoin ?? true;
  const memoryRange = recommendedMemoryRangeMb(
    systemMemory?.totalMb,
    systemMemory?.availableMb,
  );
  const effectiveMemoryMb = resolveMemoryMb(
    settings,
    systemMemory?.totalMb,
    systemMemory?.availableMb,
  );

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    void handleLaunch();
  };

  const primaryAction =
    serverSync.phase === "update"
      ? "sync"
      : serverSync.phase === "error"
        ? "recheck"
        : "launch";

  const refreshing =
    serverStatus.phase === "loading" || serverSync.phase === "probing";
  const statusBooting = !status;

  return (
    <div className="page page-overview">
      <section className="hero" aria-labelledby="overview-instance-name">
        <div className="hero-main">
          <div className="hero-head">
            <span className="hero-kicker">当前实例</span>
            <h1 id="overview-instance-name" title={activeInstance?.name}>
              {activeInstance?.name ?? status?.instanceName ?? "好友服务器"}
            </h1>
            <p className="hero-subtitle">
              {autoJoin ? "启动后自动进入服务器" : "启动到主界面"}
            </p>
          </div>

          <div className="hero-server">
            <div className="hero-server-identity">
              {serverStatus.data?.favicon ? (
                <img
                  className="server-favicon"
                  src={serverStatus.data.favicon}
                  alt=""
                />
              ) : (
                <span className="server-favicon server-favicon-fallback">
                  <GlobeIcon />
                </span>
              )}
              <div className="hero-server-address">
                <label htmlFor="overview-server-address">服务器地址</label>
                <input
                  id="overview-server-address"
                  type="text"
                  value={settings.server}
                  placeholder="play.example.com:25565"
                  autoComplete="off"
                  spellCheck={false}
                  maxLength={255}
                  onChange={(event) =>
                    updateSettings({ server: event.target.value })
                  }
                />
              </div>
            </div>

            <div className="hero-server-state">
              <StatusBadge
                tone={serverTone(serverStatus.phase)}
                label={
                  serverStatus.phase === "online"
                    ? "在线"
                    : serverStatus.phase === "loading"
                      ? "刷新中"
                      : serverStatus.phase === "offline"
                        ? "离线"
                        : serverStatus.phase === "unsupported"
                          ? "预览模式"
                          : "等待中"
                }
                pulse={serverStatus.phase === "online"}
              />
              <span className="hero-server-count">
                <strong>{serverStatus.data?.onlinePlayers ?? "—"}</strong>
                <span>/ {serverStatus.data?.maxPlayers ?? "—"}</span>
              </span>
              <button
                className={`icon-button${refreshing ? " is-spinning" : ""}`}
                type="button"
                aria-label="刷新服务器状态与同步"
                title="刷新服务器状态与同步"
                disabled={!tauriRuntime || serverAddressPending || refreshing}
                onClick={() => {
                  void refreshServerStatus();
                  void refreshServerSync();
                }}
              >
                <RefreshIcon />
              </button>
            </div>
          </div>

          <p
            className={
              serverStatus.error && serverStatus.phase === "offline"
                ? "hero-server-motd is-error"
                : "hero-server-motd"
            }
            title={serverStatus.error ?? serverStatus.data?.motd}
          >
            {serverStatus.error && serverStatus.phase === "offline"
              ? serverStatus.error
              : (serverStatus.data?.motd ??
                (serverStatus.phase === "online"
                  ? "服务器没有设置简介"
                  : "正在获取服务器简介"))}
          </p>

          <ul className="hero-facts" aria-label="运行环境">
            <li>
              <span>Minecraft</span>
              <strong>{minecraftVersion}</strong>
            </li>
            <li>
              <span>加载器</span>
              <strong>{loaderLabel}</strong>
            </li>
            <li>
              <span>延迟</span>
              <strong>
                {serverStatus.data ? `${serverStatus.data.latencyMs} ms` : "—"}
              </strong>
            </li>
            <li>
              <span>版本</span>
              <strong>{serverStatus.data?.versionName ?? "未知"}</strong>
            </li>
          </ul>

          {serverSync.data?.insecureTransport ? (
            <Notice tone="info" title="更新源使用 HTTP">
              清单和文件未加密，仅建议在可信网络使用。
            </Notice>
          ) : null}

          {serverSync.phase === "update" && serverSync.data ? (
            <Notice tone="warning" title="客户端文件需要更新">
              {serverSync.data.name ?? "Mossbridge 服务器"}
              {serverSync.data.packVersion
                ? ` ${serverSync.data.packVersion}`
                : ""}
              {" · "}
              缺失 {serverSync.data.missingFiles} 个，不一致{" "}
              {serverSync.data.mismatchedFiles} 个，需下载{" "}
              {formatBytes(serverSync.data.updateBytes)}
            </Notice>
          ) : null}

          {serverSync.phase === "error" ? (
            <Notice tone="danger" title="无法完成客户端同步检查">
              {serverSync.error}
            </Notice>
          ) : null}

          {statusBooting ? (
            <div className="boot-skeleton" aria-busy="true">
              <Skeleton rows={2} />
              <span className="visually-hidden">正在读取启动器状态</span>
            </div>
          ) : null}

          {status && !derived.javaAvailable ? (
            <Notice
              tone="warning"
              title={`未检测到 Java ${status.javaRequiredMajor}`}
              action={
                status.javaInstallSupported ? (
                  <button
                    className="button button-secondary"
                    type="button"
                    disabled={
                      !tauriRuntime ||
                      busy !== null ||
                      phase !== "idle" ||
                      controller.instanceBusy
                    }
                    onClick={() => void handleInstallJava()}
                  >
                    {busy === "installingJava" ? (
                      <>
                        <Spinner />
                        正在安装
                      </>
                    ) : (
                      "下载便携 Java 21"
                    )}
                  </button>
                ) : null
              }
            >
              {status.javaInstallSupported
                ? "仅下载最小 Temurin JRE 运行时，免安装系统组件，下载后自动校验。"
                : "请配置 JAVA_HOME 或 MOSSBRIDGE_JAVA。"}
              {status.javaError ? (
                <span className="notice-detail">{status.javaError}</span>
              ) : null}
              <JavaInstallProgressView progress={javaInstallProgress} />
              {javaInstallError ? (
                <span className="notice-detail" role="alert">
                  {javaInstallError}
                </span>
              ) : null}
            </Notice>
          ) : null}

          {error ? (
            <Notice
              tone="danger"
              title="操作失败"
              role="alert"
              action={
                <button
                  className="text-button"
                  type="button"
                  onClick={clearError}
                >
                  知道了
                </button>
              }
            >
              {error}
            </Notice>
          ) : null}
        </div>

        <div className="hero-action">
          <form className="launch-form" onSubmit={handleSubmit}>
            <details className="launch-memory-disclosure">
              <summary>
                <span className="launch-memory-summary">
                  <MemoryIcon />
                  运行内存
                </span>
                <span className="launch-memory-summary-value">
                  <span>
                    {settings.memoryMode === "auto" ? "自动" : "手动"}
                  </span>
                  <strong>{formatMemoryMb(effectiveMemoryMb)}</strong>
                </span>
                <span className="launch-memory-chevron" aria-hidden="true">
                  <ChevronDownIcon />
                </span>
              </summary>
              <div className="launch-memory-panel">
                <div className="memory-mode" role="group" aria-label="内存分配模式">
                  <button
                    className={
                      settings.memoryMode === "auto" ? "is-active" : ""
                    }
                    type="button"
                    aria-pressed={settings.memoryMode === "auto"}
                    onClick={() => updateSettings({ memoryMode: "auto" })}
                  >
                    自动
                  </button>
                  <button
                    className={
                      settings.memoryMode === "manual" ? "is-active" : ""
                    }
                    type="button"
                    aria-pressed={settings.memoryMode === "manual"}
                    onClick={() => updateSettings({ memoryMode: "manual" })}
                  >
                    手动
                  </button>
                </div>
                <div className="memory-device">
                  <span>
                    <span>机器内存</span>
                    <strong>
                      {systemMemory
                        ? `${formatMemoryMb(systemMemory.availableMb)} 可用 / ${formatMemoryMb(systemMemory.totalMb)}`
                        : "正在读取"}
                    </strong>
                  </span>
                  <span>
                    <span>推荐范围</span>
                    <strong>
                      {formatMemoryMb(memoryRange.minMb)} –{" "}
                      {formatMemoryMb(memoryRange.maxMb)}
                    </strong>
                  </span>
                </div>
                {settings.memoryMode === "manual" ? (
                  <input
                    id="overview-memory"
                    type="range"
                    min={512}
                    max={8192}
                    step={512}
                    value={settings.memoryMb}
                    aria-label="手动运行内存"
                    aria-valuetext={formatMemoryMb(settings.memoryMb)}
                    onChange={(event) =>
                      updateSettings({
                        memoryMb: Number(event.target.value),
                      })
                    }
                  />
                ) : (
                  <p>自动从推荐范围下限开始，不需要每次重新调整。</p>
                )}
              </div>
            </details>

            <div className="launch-status-row">
              <StatusBadge
                tone={syncTone(serverSync.phase)}
                label={
                  serverSync.phase === "probing"
                    ? "检查同步"
                    : serverSync.phase === "unsupported"
                      ? "常规服务器"
                      : serverSync.phase === "current"
                        ? "客户端已同步"
                        : serverSync.phase === "update"
                          ? "需要更新"
                          : "同步检查失败"
                }
                pulse={serverSync.phase === "probing"}
              />
              <StatusBadge
                tone={
                  derived.isRunning
                    ? "success"
                    : phase === "idle"
                      ? "neutral"
                      : "info"
                }
                label={
                  derived.isRunning
                    ? "游戏运行中"
                    : phase === "checking"
                      ? "准备中"
                      : phase === "launching"
                        ? "启动中"
                        : "等待启动"
                }
                pulse={phase !== "idle"}
              />
            </div>

            <button
              className="button button-primary button-large"
              type={primaryAction === "launch" ? "submit" : "button"}
              disabled={
                primaryAction === "launch"
                  ? derived.launchDisabled
                  : !tauriRuntime ||
                    serverAddressPending ||
                    busy !== null ||
                    phase !== "idle"
              }
              onClick={
                primaryAction === "sync"
                  ? () => void handleSync()
                  : primaryAction === "recheck"
                    ? () => void refreshServerSync()
                    : undefined
              }
            >
              {busy === "syncing" ? (
                <>
                  <Spinner />
                  正在更新
                </>
              ) : busy === "launching" || phase === "launching" ? (
                <>
                  <Spinner />
                  正在启动
                </>
              ) : derived.isRunning ? (
                <>
                  <Spinner />
                  游戏运行中
                </>
              ) : serverSync.phase === "probing" ? (
                <>
                  <Spinner />
                  检查同步
                </>
              ) : primaryAction === "sync" ? (
                <>
                  <DownloadIcon />
                  更新客户端
                </>
              ) : primaryAction === "recheck" ? (
                <>
                  <RefreshIcon />
                  重新检查
                </>
              ) : (
                <>
                  <PlayIcon />
                  进入服务器
                </>
              )}
            </button>

            <p className="launch-hint">
              {!tauriRuntime
                ? "浏览器预览模式下无法启动游戏。"
                : derived.isRunning
                  ? pid
                    ? `Minecraft 正在运行（PID ${pid}）`
                    : "Minecraft 正在运行"
                  : derived.launchDisabled
                    ? "启动前需要完成环境准备。"
                    : "环境已就绪，可以直接进入服务器。"}
            </p>
          </form>
        </div>
      </section>

      <div className="overview-grid">
        <SectionCard
          title="环境"
          description="实例目录、Java 与进程"
          icon={<FolderIcon />}
          actions={
            <button
              className="text-button"
              type="button"
              onClick={() => onNavigate("settings")}
            >
              全部设置
            </button>
          }
        >
          <KeyValueList
            items={[
              {
                label: "实例目录",
                value: shortPath(activeInstance?.gameRoot ?? status?.dataRoot ?? null),
                title: activeInstance?.gameRoot ?? status?.dataRoot,
              },
              {
                label: "共享文件",
                value: shortPath(status?.installRoot ?? null),
                title: status?.installRoot,
              },
              {
                label: "Java",
                value: status?.javaVersion
                  ? `Java ${status.javaVersion}`
                  : derived.javaAvailable
                    ? "已检测到"
                    : "未检测到",
                title: status?.javaPath ?? undefined,
              },
              {
                label: "进程",
                value: pid ? `PID ${pid}` : "尚未启动",
              },
            ]}
          />
          <div className="env-foot">
            <span className="env-foot-item">
              <JavaIcon />
              {status?.javaPath ? shortPath(status.javaPath) : "Java 未就绪"}
            </span>
            <span className="env-foot-item">
              <TerminalIcon />
              {pid ? `PID ${pid}` : "无运行进程"}
            </span>
          </div>
        </SectionCard>

        <SectionCard
          title="最近任务"
          description={busy ? "处理中" : `最近 ${Math.min(activities.length, 5)} 条`}
          icon={<ActivityIcon />}
          className="overview-activity"
          actions={
            <button
              className="text-button"
              type="button"
              onClick={() => onNavigate("activity")}
            >
              查看全部
              <ChevronRightIcon />
            </button>
          }
        >
          {activities.length === 0 ? (
            <EmptyState
              title="还没有活动记录"
              description="启动游戏或检查更新后，这里会显示进度。"
            />
          ) : (
            <ul className="activity-compact" aria-live="polite">
              {activities.slice(0, 5).map((activity) => (
                <li className={`activity-compact-item is-${activity.level}`} key={activity.id}>
                  <span className="activity-compact-dot" aria-hidden="true" />
                  <span className="activity-compact-stage">
                    {STAGE_LABELS[activity.stage]}
                  </span>
                  <span className="activity-compact-message">{activity.message}</span>
                  <time>{activity.time}</time>
                </li>
              ))}
            </ul>
          )}
        </SectionCard>
      </div>
    </div>
  );
}
