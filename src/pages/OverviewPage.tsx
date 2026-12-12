import { useEffect, useState } from "react";
import type { LauncherController } from "../hooks/useLauncherState";
import type { PageId } from "../types";
import { formatMemoryMb, LOADER_LABELS } from "../lib/format";
import { resolveMemoryMb } from "../lib/settings";
import {
  CheckIcon, ChevronDownIcon, DownloadIcon, InfoIcon, PackageIcon,
  PlayIcon, PlayersIcon, RefreshIcon, SignalIcon, Spinner,
} from "../components/Icons";
import { Field, KeyValueList, Modal, Notice } from "../components/Primitives";
import { LaunchNotices } from "../components/LaunchNotices";
import { InstanceThumbnail, PostcardEditor } from "../components/PostcardEditor";
import { WorldPostcard } from "../components/WorldPostcard";

const previewStats = [
  { onlinePlayers: 7, maxPlayers: 20, latencyMs: 32 },
  { onlinePlayers: 3, maxPlayers: 12, latencyMs: 48 },
  { onlinePlayers: 12, maxPlayers: 24, latencyMs: 26 },
];

export function OverviewPage({ controller, onNavigate }: {
  controller: LauncherController;
  onNavigate: (page: PageId) => void;
}) {
  const {
    tauriRuntime, status, activeInstance, instanceList, serverStatus, serverSync,
    phase, busy, pid, derived, instanceBusy, serverAddressPending,
    settings, systemMemory, accountStatus, serverAccount, handleLaunch, handleSync,
    handleSwitchInstance, refreshServerStatus, refreshServerSync, updateSettings,
  } = controller;
  const [dialog, setDialog] = useState<"switch" | "details" | "cover" | null>(null);
  const [previewing, setPreviewing] = useState(false);
  useEffect(() => {
    if (!previewing) return;
    const timer = window.setTimeout(() => setPreviewing(false), 3600);
    return () => window.clearTimeout(timer);
  }, [previewing]);

  const instances = instanceList?.instances ?? [];
  const index = instances.findIndex((instance) => instance.id === activeInstance?.id);
  const name = activeInstance?.name ?? status?.instanceName ?? "好友服务器";
  const stats = tauriRuntime ? serverStatus.data : previewStats[index];
  const offline = serverStatus.phase === "offline";
  const minecraft = serverSync.data?.minecraft ?? activeInstance?.minecraftVersion ?? status?.gameVersion;
  const loader = serverSync.data?.loader ?? activeInstance?.loader;
  const loaderLabel = loader ? `${LOADER_LABELS[loader.kind]} ${loader.version}` : "Vanilla";
  const autoJoin = serverSync.data?.autoJoin ?? activeInstance?.autoJoin ?? status?.instanceAutoJoin;
  const memory = resolveMemoryMb(settings, systemMemory?.totalMb, systemMemory?.availableMb);
  const missingName = !serverAccount && !accountStatus.profile && !settings.username.trim();
  const locked = derived.instanceActionsLocked || previewing;
  const needsUpdate = serverSync.phase === "update";
  const recheck = serverSync.phase === "error";
  const checking = serverAddressPending || serverSync.phase === "probing";
  const traveling = previewing || phase === "checking" || phase === "launching" ||
    busy === "launching" || busy === "syncing" || busy === "preparing";
  const disabled = tauriRuntime
    ? needsUpdate || recheck
      ? locked
      : derived.launchDisabled
    : locked || !activeInstance;

  function switchTo(id: string) {
    if (locked) return;
    setDialog(null);
    if (id !== activeInstance?.id) void handleSwitchInstance(id);
  }

  function start() {
    if (disabled) return;
    if (!tauriRuntime) setPreviewing(true);
    else if (needsUpdate) void handleSync();
    else if (recheck) void refreshServerSync();
    else void handleLaunch();
  }

  function launchLabel() {
    if (previewing) return "启动演示中";
    if (derived.isRunning) return "游戏运行中";
    if (busy === "syncing") return "正在更新";
    if (busy === "installingJava") return "正在安装 Java";
    if (traveling) return phase === "checking" ? "正在准备" : "正在启动";
    if (instanceBusy) return "处理中";
    if (checking) return "检查同步";
    if (needsUpdate) return "更新客户端";
    if (recheck) return "重新检查";
    return autoJoin === false ? "启动游戏" : "进入服务器";
  }

  function statusLabel() {
    if (!tauriRuntime) return previewing ? "模拟启动，不会打开游戏" : "浏览器预览";
    if (derived.isRunning) return pid ? `运行中 · PID ${pid}` : "游戏运行中";
    if (traveling || checking || instanceBusy) return launchLabel();
    if (recheck) return "同步检查失败";
    if (needsUpdate) return "客户端需要更新";
    if (!status) return "等待启动器就绪";
    if (!derived.javaAvailable) return "等待安装 Java";
    if (missingName) return "请设置游戏昵称";
    return serverSync.phase === "current" ? "客户端已同步" : "常规服务器";
  }

  const working = traveling || checking || instanceBusy || busy === "installingJava";
  const ready = tauriRuntime && !disabled && !needsUpdate && !recheck;
  return (
    <div className="page-overview">
      <WorldPostcard instances={instances} index={index} locked={locked} traveling={traveling}
        onSwitch={switchTo} />

      <LaunchNotices key={activeInstance?.id} controller={controller} />
      {tauriRuntime && missingName && (
        <Notice tone="warning" title="请先设置游戏昵称" action={
          <button type="button" className="text-button" onClick={() => onNavigate("account")}>前往账户</button>
        } />
      )}

      <div className="launchpad">
        <div className="world-identity">
          <h1>
            <button className="world-title" type="button" aria-haspopup="dialog" title={`${name} · 切换实例`}
              onClick={() => setDialog("switch")}>
              <span>{name}</span><ChevronDownIcon />
            </button>
          </h1>
          <div className="world-meta">
            <button type="button" title="服务器与运行环境" onClick={() => setDialog("details")}>
              <PlayersIcon />
              {offline ? "服务器离线" : serverAddressPending || !stats ? "正在查询" : `${stats.onlinePlayers} / ${stats.maxPlayers} 在线`}
              {!offline && !serverAddressPending && stats && <><SignalIcon />{stats.latencyMs} ms</>}
            </button>
            {tauriRuntime && (
              <button type="button" aria-label="刷新服务器状态与同步" title="刷新服务器状态与同步"
                disabled={locked || checking || serverStatus.phase === "loading"}
                onClick={() => { void refreshServerStatus(); void refreshServerSync(); }}>
                <RefreshIcon />
              </button>
            )}
          </div>
        </div>
        <button type="button" className="launch-button" disabled={disabled} onClick={start}
          title={tauriRuntime ? undefined : "浏览器预览仅演示启动动画"}>
          {working ? <Spinner /> : needsUpdate ? <DownloadIcon /> : recheck ? <RefreshIcon /> : <PlayIcon />}
          {launchLabel()}
        </button>
      </div>

      <footer className="world-footer">
        <button type="button" title="查看运行环境" onClick={() => setDialog("details")}>
          <PackageIcon /><span>Minecraft {minecraft ?? "—"}</span><span>{loaderLabel}</span>
        </button>
        <button type="button" title="查看下载任务" onClick={() => onNavigate("activity")}>
          {ready ? <CheckIcon /> : <InfoIcon />}<span role="status">{statusLabel()}</span>
        </button>
      </footer>

      <Modal open={dialog === "switch"} onClose={() => setDialog(null)} title="切换实例" size="small"
        footer={<>
          {activeInstance && <button type="button" className="text-button" onClick={() => setDialog("cover")}>编辑当前封面</button>}
          <button type="button" className="button" onClick={() => onNavigate("instances")}>管理实例</button>
        </>}>
        {instances.length === 0 && <p>还没有实例，可以从整合包创建。</p>}
        {dialog === "switch" && instances.map((instance) => (
          <button type="button" className="switch-choice" key={instance.id} disabled={locked}
            aria-current={instance.id === activeInstance?.id ? "true" : undefined} onClick={() => switchTo(instance.id)}>
            <InstanceThumbnail id={instance.id} />
            <span>{instance.name}<small>{instance.minecraftVersion} · {instance.loader ? LOADER_LABELS[instance.loader.kind] : "Vanilla"}</small></span>
            {instance.id === activeInstance?.id && <CheckIcon />}
          </button>
        ))}
      </Modal>
      {dialog === "cover" && activeInstance && <PostcardEditor instance={activeInstance} onClose={() => setDialog(null)} />}
      <Modal open={dialog === "details"} onClose={() => setDialog(null)} title="服务器与运行环境" description={name}
        footer={<button type="button" className="button" onClick={() => onNavigate("settings")}>全部设置</button>}>
        <Field label="服务器地址">
          <input value={settings.server} maxLength={255} autoComplete="off" spellCheck={false}
            disabled={instanceBusy || !!busy || phase !== "idle" || previewing}
            onChange={(event) => updateSettings({ server: event.target.value })} />
        </Field>
        {offline ? <Notice tone="warning" title="服务器离线">{serverStatus.error}</Notice> : serverStatus.data && (
          <div className="server-description">
            {serverStatus.data.favicon && <img src={serverStatus.data.favicon} alt="" />}
            <p>{serverStatus.data.motd || "暂无服务器简介"}</p>
          </div>
        )}
        <KeyValueList items={[
          { label: "服务器版本", value: serverStatus.data?.versionName ?? "—" },
          { label: "启动行为", value: autoJoin === false ? "进入主界面" : "自动进入服务器" },
          { label: "运行内存", value: `${settings.memoryMode === "auto" ? "自动" : "手动"} · ${formatMemoryMb(memory)}` },
          { label: "Java", value: status?.javaVersion ?? status?.javaPath ?? "—", title: status?.javaPath ?? undefined },
          { label: "实例目录", value: activeInstance?.gameRoot ?? status?.dataRoot ?? "—" },
          { label: "共享文件", value: status?.installRoot ?? "—" },
          { label: "进程", value: pid ? `PID ${pid}` : "尚未启动" },
        ]} />
      </Modal>
    </div>
  );
}
