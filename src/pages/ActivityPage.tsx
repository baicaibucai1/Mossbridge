import { useMemo, useState } from "react";
import { STAGE_LABELS, type LauncherController } from "../hooks/useLauncherState";
import type { StageKind, StageLevel } from "../api";
import { formatBytes } from "../lib/format";
import {
  ActivityIcon,
  DownloadIcon,
  RefreshIcon,
  TrashIcon,
} from "../components/Icons";
import {
  EmptyState,
  Notice,
  PageHeader,
  ProgressBar,
  SectionCard,
  StatusBadge,
  type Tone,
} from "../components/Primitives";

type Filter = "all" | "running" | "errors";

const LEVEL_TONE: Record<StageLevel, Tone> = {
  info: "info",
  success: "success",
  warning: "warning",
  error: "danger",
};

const LEVEL_LABEL: Record<StageLevel, string> = {
  info: "进行中",
  success: "成功",
  warning: "警告",
  error: "失败",
};

function isActiveStage(stage: StageKind): boolean {
  return (
    stage === "checking" ||
    stage === "downloading" ||
    stage === "installing" ||
    stage === "preparing" ||
    stage === "launching" ||
    stage === "running"
  );
}

export function ActivityPage({ controller }: { controller: LauncherController }) {
  const {
    activities,
    clearActivities,
    busy,
    phase,
    pid,
    javaInstallProgress,
    serverSync,
    refreshServerSync,
    refreshServerStatus,
    tauriRuntime,
  } = controller;

  const [filter, setFilter] = useState<Filter>("all");

  const filtered = useMemo(() => {
    if (filter === "errors") {
      return activities.filter((entry) => entry.level === "error");
    }
    if (filter === "running") {
      return activities.filter((entry) => isActiveStage(entry.stage));
    }
    return activities;
  }, [activities, filter]);

  const currentTask = useMemo(() => {
    if (busy === "installingJava") {
      return {
        title: "安装 Java 21",
        stage: "下载并校验 Temurin JRE",
        message: javaInstallProgress?.message ?? "正在准备安装",
        value:
          javaInstallProgress?.downloadedBytes &&
          javaInstallProgress?.totalBytes
            ? (javaInstallProgress.downloadedBytes /
                javaInstallProgress.totalBytes) *
              100
            : null,
        detail:
          javaInstallProgress?.downloadedBytes != null &&
          javaInstallProgress?.totalBytes != null
            ? `${formatBytes(javaInstallProgress.downloadedBytes)} / ${formatBytes(
                javaInstallProgress.totalBytes,
              )}`
            : null,
      };
    }
    if (busy === "syncing") {
      return {
        title: "更新客户端文件",
        stage: "正在下载并校验服务器文件",
        message: "更新完成后会自动重新检查同步状态",
        value: null,
        detail: null,
      };
    }
    if (busy === "launching" || phase === "checking" || phase === "launching") {
      return {
        title: "启动 Minecraft",
        stage: phase === "checking" ? "检查并准备客户端" : "正在启动进程",
        message: "首次启动会下载并安装运行库，可能需要几分钟",
        value: null,
        detail: pid ? `PID ${pid}` : null,
      };
    }
    if (phase === "running") {
      return {
        title: "Minecraft 运行中",
        stage: "游戏进程已启动",
        message: pid ? `进程 PID ${pid}` : "游戏正在运行",
        value: 100,
        detail: null,
      };
    }
    return null;
  }, [busy, javaInstallProgress, phase, pid]);

  return (
    <div className="page page-activity">
      <PageHeader
        kicker="DOWNLOADS & TASKS"
        title="下载任务"
        description="下载、安装与启动任务会在这里显示阶段、进度和错误详情。"
        actions={
          <button
            className="button button-secondary"
            type="button"
            disabled={activities.length === 0}
            onClick={clearActivities}
          >
            <TrashIcon />
            清空记录
          </button>
        }
      />

      <SectionCard
        title="当前任务"
        description={currentTask ? currentTask.stage : "没有正在进行的任务"}
        icon={<ActivityIcon />}
        actions={
          currentTask ? (
            <StatusBadge tone="info" label="进行中" pulse />
          ) : (
            <StatusBadge tone="neutral" label="空闲" />
          )
        }
      >
        {currentTask ? (
          <div className="task-card">
            <div className="task-card-head">
              <strong>{currentTask.title}</strong>
              {currentTask.detail ? <span>{currentTask.detail}</span> : null}
            </div>
            <ProgressBar
              value={currentTask.value}
              label={currentTask.title}
              indeterminate={currentTask.value === null}
            />
            <p className="task-card-message">{currentTask.message}</p>
          </div>
        ) : (
          <EmptyState
            title="当前没有任务"
            description="启动游戏、更新客户端或安装 Java 时，这里会显示实时进度。"
            icon={<DownloadIcon />}
            action={
              <div className="section-actions">
                <button
                  className="button button-secondary"
                  type="button"
                  disabled={!tauriRuntime || serverSync.phase === "probing"}
                  onClick={() => {
                    void refreshServerStatus();
                    void refreshServerSync();
                  }}
                >
                  <RefreshIcon />
                  重新检查服务器
                </button>
              </div>
            }
          />
        )}
      </SectionCard>

      <SectionCard
        title="历史记录"
        description={`共 ${activities.length} 条`}
        icon={<ActivityIcon />}
        actions={
          <div className="filter-tabs" role="tablist" aria-label="记录筛选">
            {(
              [
                { id: "all", label: "全部" },
                { id: "running", label: "进行中" },
                { id: "errors", label: "失败" },
              ] as const
            ).map((tab) => (
              <button
                className={`filter-tab${filter === tab.id ? " is-active" : ""}`}
                type="button"
                role="tab"
                aria-selected={filter === tab.id}
                key={tab.id}
                onClick={() => setFilter(tab.id)}
              >
                {tab.label}
              </button>
            ))}
          </div>
        }
      >
        {filtered.length === 0 ? (
          <EmptyState
            title={filter === "all" ? "还没有活动记录" : "没有匹配的记录"}
            description={
              filter === "all"
                ? "启动游戏、检查同步或安装 Java 后，这里会记录每一步。"
                : "切换筛选条件查看其他记录。"
            }
          />
        ) : (
          <ol className="activity-timeline" aria-live="polite">
            {filtered.map((entry) => (
              <li
                className={`activity-entry is-${entry.level}`}
                key={entry.id}
              >
                <span className="activity-entry-dot" aria-hidden="true" />
                <div className="activity-entry-body">
                  <div className="activity-entry-head">
                    <StatusBadge
                      tone={LEVEL_TONE[entry.level]}
                      label={LEVEL_LABEL[entry.level]}
                    />
                    <span className="activity-entry-stage">
                      {STAGE_LABELS[entry.stage]}
                    </span>
                    <time>{entry.time}</time>
                  </div>
                  <p className="activity-entry-message">{entry.message}</p>
                </div>
              </li>
            ))}
          </ol>
        )}
      </SectionCard>

      {serverSync.phase === "error" ? (
        <Notice tone="danger" title="同步检查失败">
          {serverSync.error}
        </Notice>
      ) : null}
    </div>
  );
}
