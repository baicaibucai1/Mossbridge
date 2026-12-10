import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check as checkForUpdate, type Update } from "@tauri-apps/plugin-updater";
import {
  applyServerSync,
  checkServerSync,
  choosePackDestination,
  choosePackFile,
  clearCurseForgeApiKey,
  createInstance,
  downloadServerPack,
  exportInstancePack,
  getAccountStatus,
  getLauncherStatus,
  getInstances,
  getServerStatus,
  inspectPack,
  installJava,
  installPackInstance,
  isTauriRuntime,
  launchGame,
  listServerPacks,
  setCurseForgeApiKey,
  signInMicrosoft,
  signOutMicrosoft,
  subscribeToLauncherEvents,
  switchInstance,
  updateInstanceServer,
  type AccountStatus,
  type DeviceCodePrompt,
  type GameInstance,
  type InstallPackInstanceRequest,
  type InstanceList,
  type LauncherStatus,
  type LoaderKind,
  type MinecraftProfile,
  type PackCatalog,
  type PackCatalogEntry,
  type PackFormat,
  type PackInspection,
  type ServerStatus,
  type ServerSyncStatus,
  type StageKind,
  type StageLevel,
  type StagePayload,
} from "./api";
import {
  BOOT_MIN_DURATION_MS,
  DEFAULT_SERVER_ADDRESS,
  SERVER_ADDRESS_DEBOUNCE_MS,
  SERVER_REFRESH_INTERVAL_MS,
  SERVER_SYNC_REFRESH_INTERVAL_MS,
  loadLoadingMessages,
} from "./launcher-config";
import brandIcon from "../docs/icon-concepts/mossbridge-icon-white.svg";

const SETTINGS_KEY = "mossbridge-settings";
const LEGACY_SETTINGS_KEY = "mc-launcher-settings";
const DEFAULT_SETTINGS = {
  username: "Player",
  memoryMb: 2048,
  server: DEFAULT_SERVER_ADDRESS,
  oauthClientId: "",
};

const LOADER_LABELS: Record<LoaderKind, string> = {
  vanilla: "Vanilla",
  fabric: "Fabric",
  quilt: "Quilt",
  forge: "Forge",
  neoForge: "NeoForge",
};

type Settings = typeof DEFAULT_SETTINGS;
type BusyState =
  | "preparing"
  | "launching"
  | "syncing"
  | "installingJava"
  | null;
type GamePhase = "idle" | "checking" | "launching" | "running";
type ServerStatusPhase = "idle" | "loading" | "online" | "offline" | "unsupported";

interface ServerStatusState {
  phase: ServerStatusPhase;
  data: ServerStatus | null;
  error: string | null;
  checkedAt: number | null;
}

type ServerSyncPhase =
  | "probing"
  | "unsupported"
  | "current"
  | "update"
  | "error";

interface ServerSyncState {
  phase: ServerSyncPhase;
  data: ServerSyncStatus | null;
  error: string | null;
}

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
        typeof saved.server === "string" && saved.server.trim()
          ? saved.server
          : DEFAULT_SETTINGS.server,
      oauthClientId:
        typeof saved.oauthClientId === "string"
          ? saved.oauthClientId.slice(0, 128)
          : DEFAULT_SETTINGS.oauthClientId,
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

function withActiveInstance(
  list: InstanceList,
  next: GameInstance,
): InstanceList {
  const exists = list.instances.some((instance) => instance.id === next.id);
  return {
    ...list,
    activeId: next.id,
    instances: exists
      ? list.instances.map((instance) =>
          instance.id === next.id
            ? { ...instance, ...next, active: true }
            : { ...instance, active: false },
        )
      : [
          ...list.instances.map((instance) => ({ ...instance, active: false })),
          { ...next, active: true },
        ],
  };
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

type UpdateStatus =
  | "idle"
  | "checking"
  | "available"
  | "current"
  | "installing"
  | "error";

export default function App() {
  const tauriRuntime = isTauriRuntime();
  const nextActivityId = useRef(1);
  const [status, setStatus] = useState<LauncherStatus | null>(null);
  const [accountStatus, setAccountStatus] = useState<AccountStatus>({
    configured: false,
    profile: null,
  });
  const [accountBusy, setAccountBusy] = useState(false);
  const [accountError, setAccountError] = useState<string | null>(null);
  const [devicePrompt, setDevicePrompt] = useState<DeviceCodePrompt | null>(
    null,
  );
  const [settings, setSettings] = useState<Settings>(loadSettings);
  const [appVersion, setAppVersion] = useState("0.1.1");
  const [updateInfo, setUpdateInfo] = useState<Update | null>(null);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>("idle");
  const [updateMessage, setUpdateMessage] = useState<string | null>(null);
  const [updateDismissed, setUpdateDismissed] = useState(false);
  const [activities, setActivities] = useState<ActivityEntry[]>([]);
  const [busy, setBusy] = useState<BusyState>(null);
  const [phase, setPhase] = useState<GamePhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const [pid, setPid] = useState<number | null>(null);
  const [bootReady, setBootReady] = useState(false);
  const [bootMounted, setBootMounted] = useState(true);
  const [statusSettled, setStatusSettled] = useState(false);
  const [serverStatus, setServerStatus] = useState<ServerStatusState>({
    phase: "idle",
    data: null,
    error: null,
    checkedAt: null,
  });
  const [serverSync, setServerSync] = useState<ServerSyncState>({
    phase: "probing",
    data: null,
    error: null,
  });
  const [instanceList, setInstanceList] = useState<InstanceList | null>(null);
  const [instanceDialogOpen, setInstanceDialogOpen] = useState(false);
  const [settingsDialogOpen, setSettingsDialogOpen] = useState(false);
  const [instanceBusy, setInstanceBusy] = useState(false);
  const [instanceDialogError, setInstanceDialogError] = useState<string | null>(
    null,
  );
  const [javaInstallMessage, setJavaInstallMessage] = useState<string | null>(
    null,
  );
  const [javaInstallError, setJavaInstallError] = useState<string | null>(null);
  const initialSettings = useRef(loadSettings());
  const bootStartedAt = useRef(performance.now());
  const loadingMessages = useRef(loadLoadingMessages());
  const serverRequestId = useRef(0);
  const syncRequestId = useRef(0);
  const instanceOperationActive = useRef(false);
  const javaInstallActive = useRef(false);
  const accountProfile = accountStatus.profile;
  const microsoftConfigured =
    accountStatus.configured || Boolean(settings.oauthClientId.trim());
  const activeServerAddress =
    settings.server.trim() || DEFAULT_SERVER_ADDRESS;
  const [debouncedServerAddress, setDebouncedServerAddress] =
    useState(activeServerAddress);
  const serverAddressPending = activeServerAddress !== debouncedServerAddress;
  const activeInstance =
    instanceList?.instances.find(
      (instance) => instance.id === instanceList.activeId,
    ) ?? null;
  const closeInstanceDialog = useCallback(
    () => setInstanceDialogOpen(false),
    [],
  );
  const closeSettingsDialog = useCallback(
    () => setSettingsDialogOpen(false),
    [],
  );

  const checkUpdates = useCallback(
    async (manual: boolean) => {
      if (!tauriRuntime) {
        return;
      }
      if (manual) {
        setUpdateStatus("checking");
        setUpdateMessage(null);
      }
      try {
        const update = await checkForUpdate();
        if (update) {
          setUpdateInfo(update);
          setUpdateStatus("available");
          setUpdateDismissed(false);
          setUpdateMessage(null);
        } else {
          setUpdateInfo(null);
          setUpdateStatus(manual ? "current" : "idle");
          if (manual) {
            setUpdateMessage("当前已是最新版本");
          }
        }
      } catch (reason) {
        if (manual) {
          setUpdateStatus("error");
          setUpdateMessage(errorMessage(reason));
        } else {
          console.warn("自动检查更新失败", reason);
        }
      }
    },
    [tauriRuntime],
  );

  const installUpdate = useCallback(async () => {
    if (!updateInfo || updateStatus === "installing") {
      return;
    }
    setUpdateStatus("installing");
    setUpdateMessage("正在下载并安装更新，完成后启动器会自动重启…");
    try {
      await updateInfo.downloadAndInstall();
      await relaunch();
    } catch (reason) {
      setUpdateStatus("error");
      setUpdateMessage(errorMessage(reason));
    }
  }, [updateInfo, updateStatus]);

  useEffect(() => {
    if (!tauriRuntime) {
      return;
    }
    void getVersion()
      .then(setAppVersion)
      .catch(() => undefined);
    const timer = window.setTimeout(() => {
      void checkUpdates(false);
    }, 2500);
    return () => window.clearTimeout(timer);
  }, [checkUpdates, tauriRuntime]);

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
      })
      .finally(() => {
        if (!cancelled) {
          setStatusSettled(true);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [pushActivity, tauriRuntime]);

  useEffect(() => {
    let cancelled = false;

    getAccountStatus()
      .then((next) => {
        if (!cancelled) {
          setAccountStatus(next);
        }
      })
      .catch((reason) => {
        if (!cancelled) {
          setAccountError(errorMessage(reason));
        }
      });

    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;

    const loadInstances = async () => {
      try {
        let list = await getInstances();
        if (cancelled) {
          return;
        }

        let active =
          list.instances.find((instance) => instance.id === list.activeId) ??
          null;
        const savedServer = initialSettings.current.server.trim();
        if (
          active &&
          list.instances.length === 1 &&
          active.id === "default" &&
          active.server === DEFAULT_SERVER_ADDRESS &&
          savedServer &&
          savedServer !== active.server
        ) {
          try {
            const migrated = await updateInstanceServer(savedServer);
            if (cancelled) {
              return;
            }
            active = migrated;
            list = {
              ...list,
              activeId: migrated.id,
              instances: list.instances.map((instance) =>
                instance.id === migrated.id ? migrated : instance,
              ),
            };
          } catch {
            // Keep the backend default; the user can edit the address again.
          }
        }

        setInstanceList(list);
        if (active) {
          setSettings((current) => ({ ...current, server: active.server }));
          setDebouncedServerAddress(active.server);
        }
      } catch (reason) {
        if (!cancelled) {
          setError(errorMessage(reason));
        }
      }
    };

    void loadInstances();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!tauriRuntime || !activeInstance || instanceBusy) {
      return;
    }

    const server = settings.server.trim();
    if (!server || server === activeInstance.server) {
      return;
    }

    let cancelled = false;
    const timer = window.setTimeout(() => {
      updateInstanceServer(server)
        .then((updated) => {
          if (cancelled) {
            return;
          }
          setInstanceList((current) =>
            current
              ? {
                  ...current,
                  instances: current.instances.map((instance) =>
                    instance.id === updated.id ? updated : instance,
                  ),
                }
              : current,
          );
        })
        .catch((reason) => {
          if (!cancelled) {
            setError(errorMessage(reason));
          }
        });
    }, SERVER_ADDRESS_DEBOUNCE_MS);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [activeInstance, instanceBusy, settings.server, tauriRuntime]);

  useEffect(() => {
    if (!statusSettled) {
      return;
    }

    let cancelled = false;
    const completeBoot = async () => {
      const elapsed = performance.now() - bootStartedAt.current;
      const remaining = Math.max(0, BOOT_MIN_DURATION_MS - elapsed);
      if (remaining > 0) {
        await new Promise((resolve) => window.setTimeout(resolve, remaining));
      }
      try {
        await document.fonts?.ready;
      } catch {}
      if (!cancelled) {
        setBootReady(true);
      }
    };
    void completeBoot();

    return () => {
      cancelled = true;
    };
  }, [statusSettled]);

  useEffect(() => {
    const timer = window.setTimeout(() => setBootReady(true), 5_000);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    if (!bootReady) {
      return;
    }

    const timer = window.setTimeout(() => setBootMounted(false), 280);
    return () => window.clearTimeout(timer);
  }, [bootReady]);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedServerAddress(activeServerAddress);
    }, SERVER_ADDRESS_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [activeServerAddress]);

  const refreshServerStatus = useCallback(async (addressOverride?: string) => {
    if (!tauriRuntime) {
      setServerStatus({
        phase: "unsupported",
        data: null,
        error: null,
        checkedAt: null,
      });
      return;
    }

    const requestId = ++serverRequestId.current;
    setServerStatus((current) => ({
      ...current,
      phase: "loading",
      error: null,
    }));

    try {
      const data = await getServerStatus(
        addressOverride?.trim() || debouncedServerAddress,
      );
      if (requestId !== serverRequestId.current) {
        return;
      }
      setServerStatus({
        phase: "online",
        data,
        error: null,
        checkedAt: Date.now(),
      });
    } catch (reason) {
      if (requestId !== serverRequestId.current) {
        return;
      }
      setServerStatus((current) => ({
        phase: "offline",
        data: current.data,
        error: errorMessage(reason),
        checkedAt: Date.now(),
      }));
    }
  }, [debouncedServerAddress, tauriRuntime]);

  useEffect(() => {
    void refreshServerStatus();
    if (!tauriRuntime) {
      return;
    }

    const timer = window.setInterval(() => {
      void refreshServerStatus();
    }, SERVER_REFRESH_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [refreshServerStatus, tauriRuntime]);

  const refreshServerSync = useCallback(async (addressOverride?: string) => {
    if (!tauriRuntime) {
      setServerSync({
        phase: "unsupported",
        data: null,
        error: null,
      });
      return;
    }

    const requestId = ++syncRequestId.current;
    setServerSync((current) => ({
      ...current,
      phase: "probing",
      error: null,
    }));

    try {
      const data = await checkServerSync(
        addressOverride?.trim() || debouncedServerAddress,
      );
      if (requestId !== syncRequestId.current) {
        return;
      }
      setServerSync({
        phase: !data.supported
          ? "unsupported"
          : data.missingFiles + data.mismatchedFiles > 0
            ? "update"
            : "current",
        data,
        error: null,
      });
    } catch (reason) {
      if (requestId !== syncRequestId.current) {
        return;
      }
      setServerSync((current) => ({
        phase: "error",
        data: current.data,
        error: errorMessage(reason),
      }));
    }
  }, [debouncedServerAddress, tauriRuntime]);

  useEffect(() => {
    void refreshServerSync();
    if (!tauriRuntime) {
      return;
    }

    const timer = window.setInterval(() => {
      void refreshServerSync();
    }, SERVER_SYNC_REFRESH_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [refreshServerSync, tauriRuntime]);

  useEffect(() => {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
  }, [settings]);

  useEffect(() => {
    let disposed = false;
    let unsubscribe: (() => void) | undefined;

    subscribeToLauncherEvents({
      onStage: (payload: StagePayload) => {
        pushActivity(payload.stage, payload.message, payload.level);
        const nextPhase = instanceOperationActive.current
          ? null
          : phaseFromStage(payload.stage);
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
      onJavaInstall: (payload) => {
        setJavaInstallMessage(payload.message);
        pushActivity(
          payload.phase === "complete" ? "preparing" : "downloading",
          payload.message,
          payload.phase === "complete" ? "success" : "info",
        );
      },
      onAuthDeviceCode: (payload) => {
        setDevicePrompt(payload);
        setAccountError(null);
        pushActivity("checking", "请在浏览器中完成微软账号登录");
      },
      onAccountChanged: (profile) => {
        setAccountStatus({ configured: true, profile });
        setDevicePrompt(null);
        setAccountError(null);
        pushActivity(
          "preparing",
          `已登录微软账号 ${profile.name}`,
          "success",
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

  const adoptInstance = useCallback(
    async (next: GameInstance) => {
      serverRequestId.current += 1;
      syncRequestId.current += 1;
      setSettings((current) => ({ ...current, server: next.server }));
      setDebouncedServerAddress(next.server);
      setServerStatus({
        phase: "idle",
        data: null,
        error: null,
        checkedAt: null,
      });
      setServerSync({ phase: "probing", data: null, error: null });
      setActivities([]);
      setReady(false);
      setPid(null);
      setPhase("idle");
      setError(null);
      void refreshServerStatus(next.server);
      void refreshServerSync(next.server);
      pushActivity("preparing", `已切换到实例「${next.name}」`, "success");

      try {
        setStatus(await getLauncherStatus());
      } catch (reason) {
        setError(errorMessage(reason));
      }
    },
    [pushActivity, refreshServerStatus, refreshServerSync],
  );

  const handleSwitchInstance = async (id: string): Promise<boolean> => {
    if (!tauriRuntime || instanceBusy) {
      return false;
    }
    if (id === activeInstance?.id) {
      setInstanceDialogOpen(false);
      return true;
    }
    if (busy || phase !== "idle") {
      setInstanceDialogError("游戏运行或任务进行中时不能切换实例");
      return false;
    }

    setInstanceBusy(true);
    instanceOperationActive.current = true;
    setInstanceDialogError(null);
    try {
      const next = await switchInstance(id);
      setInstanceList((current) =>
        current ? withActiveInstance(current, next) : current,
      );
      await adoptInstance(next);
      setInstanceDialogOpen(false);
      return true;
    } catch (reason) {
      setInstanceDialogError(errorMessage(reason));
      return false;
    } finally {
      instanceOperationActive.current = false;
      setPhase("idle");
      setInstanceBusy(false);
    }
  };

  const handleCreateInstance = async (
    name: string,
    server: string,
  ): Promise<boolean> => {
    if (!tauriRuntime || instanceBusy) {
      return false;
    }
    if (busy || phase !== "idle") {
      setInstanceDialogError("游戏运行或任务进行中时不能创建实例");
      return false;
    }

    setInstanceBusy(true);
    instanceOperationActive.current = true;
    setInstanceDialogError(null);
    try {
      const next = await createInstance({ name, server });
      setInstanceList((current) =>
        current ? withActiveInstance(current, next) : current,
      );
      await adoptInstance(next);
      setInstanceDialogOpen(false);
      return true;
    } catch (reason) {
      setInstanceDialogError(errorMessage(reason));
      return false;
    } finally {
      instanceOperationActive.current = false;
      setPhase("idle");
      setInstanceBusy(false);
    }
  };

  const handleInstallPackInstance = async (
    request: InstallPackInstanceRequest,
    loaderKind: LoaderKind | null,
  ): Promise<boolean> => {
    if (!tauriRuntime || instanceBusy) {
      return false;
    }
    if (busy || phase !== "idle") {
      setInstanceDialogError("游戏运行或任务进行中时不能安装整合包");
      return false;
    }

    setInstanceBusy(true);
    instanceOperationActive.current = true;
    setInstanceDialogError(null);
    pushActivity(
      "preparing",
      `正在创建实例「${request.name}」并安装整合包`,
    );
    try {
      const next = await installPackInstance(request);
      setInstanceList((current) =>
        current ? withActiveInstance(current, next) : current,
      );
      await adoptInstance(next);
      pushActivity(
        "preparing",
        loaderKind && loaderKind !== "vanilla"
          ? `实例「${next.name}」的客户端文件已安装；首次启动将自动安装 ${LOADER_LABELS[loaderKind]} 运行时`
          : `实例「${next.name}」已创建，整合包安装完成`,
        "success",
      );
      setInstanceDialogOpen(false);
      return true;
    } catch (reason) {
      setInstanceDialogError(errorMessage(reason));
      return false;
    } finally {
      instanceOperationActive.current = false;
      setPhase("idle");
      setInstanceBusy(false);
    }
  };

  const handleLaunch = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (
      !tauriRuntime ||
      busy ||
      instanceBusy ||
      phase !== "idle" ||
      serverAddressPending ||
      serverSync.phase === "probing" ||
      serverSync.phase === "update" ||
      serverSync.phase === "error"
    ) {
      return;
    }

    const username = (accountProfile?.name ?? settings.username).trim();
    if (!username) {
      setError("请输入游戏用户名");
      return;
    }

    setBusy("launching");
    setPhase("checking");
    setError(null);
    setReady(false);
    pushActivity(
      "checking",
      `正在为 ${accountProfile?.name ?? username} 准备游戏环境`,
    );

    try {
      const result = await launchGame({
        username,
        memoryMb: Math.min(16384, Math.max(512, settings.memoryMb)),
        server: activeServerAddress || null,
        width: 1280,
        height: 720,
        clientId: settings.oauthClientId.trim() || null,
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

  const handleSync = async () => {
    if (!tauriRuntime || busy || instanceBusy || phase !== "idle") {
      return;
    }

    setBusy("syncing");
    setError(null);
    pushActivity("downloading", "正在更新服务器客户端文件");

    try {
      const result = await applyServerSync(debouncedServerAddress);
      pushActivity(
        "preparing",
        `已更新 ${result.updatedFiles} 个文件（${formatBytes(
          result.downloadedBytes,
        )}），跳过 ${result.skippedFiles} 个一致文件`,
        "success",
      );
      await refreshServerSync();
    } catch (reason) {
      const message = errorMessage(reason);
      setError(message);
      pushActivity("error", message, "error");
    } finally {
      setBusy(null);
    }
  };

  const handleInstallJava = async (): Promise<boolean> => {
    if (
      !tauriRuntime ||
      busy ||
      instanceBusy ||
      phase !== "idle" ||
      javaInstallActive.current
    ) {
      return false;
    }

    javaInstallActive.current = true;
    setBusy("installingJava");
    setJavaInstallError(null);
    setJavaInstallMessage("正在获取 Temurin Java 21 运行时信息");
    setError(null);
    pushActivity("downloading", "正在安装 Temurin Java 21");

    try {
      const result = await installJava();
      let refreshed: LauncherStatus | null = null;
      try {
        refreshed = await getLauncherStatus();
      } catch {
        // The installed path is enough to unblock the launch button even if
        // the status refresh races with the filesystem.
      }
      if (refreshed) {
        setStatus({
          ...refreshed,
          javaPath: refreshed.javaPath ?? result.path,
          javaVersion: refreshed.javaVersion ?? result.version,
          javaError: null,
        });
      }
      setJavaInstallMessage(`Java ${result.version} 已安装并完成校验`);
      pushActivity(
        "preparing",
        `Java ${result.version} 已就绪，可以启动游戏`,
        "success",
      );
      return true;
    } catch (reason) {
      const message = errorMessage(reason);
      setJavaInstallError(message);
      setError(message);
      setJavaInstallMessage(null);
      pushActivity("error", message, "error");
      return false;
    } finally {
      javaInstallActive.current = false;
      setPhase("idle");
      setBusy(null);
    }
  };

  const handleMicrosoftSignIn = async () => {
    if (!tauriRuntime || accountBusy || busy !== null || instanceBusy) {
      return;
    }

    setAccountBusy(true);
    setAccountError(null);
    setDevicePrompt(null);
    pushActivity("checking", "正在申请微软设备码");
    try {
      const profile = await signInMicrosoft(
        settings.oauthClientId.trim() || null,
      );
      setAccountStatus({ configured: true, profile });
    } catch (reason) {
      const message = errorMessage(reason);
      setAccountError(message);
      setDevicePrompt(null);
      pushActivity("error", message, "error");
    } finally {
      setAccountBusy(false);
    }
  };

  const handleMicrosoftSignOut = async () => {
    if (!tauriRuntime || accountBusy || busy !== null) {
      return;
    }

    setAccountBusy(true);
    setAccountError(null);
    try {
      await signOutMicrosoft();
      setAccountStatus((current) => ({ ...current, profile: null }));
      setDevicePrompt(null);
      pushActivity("preparing", "已退出微软账号，将使用离线用户名", "warning");
    } catch (reason) {
      const message = errorMessage(reason);
      setAccountError(message);
      pushActivity("error", message, "error");
    } finally {
      setAccountBusy(false);
    }
  };

  const javaAvailable = Boolean(status?.javaPath);
  const isRunning = phase === "running";
  const instanceActionsLocked =
    instanceBusy || busy !== null || phase !== "idle";
  const syncBlocked =
    serverAddressPending ||
    serverSync.phase === "probing" ||
    serverSync.phase === "update" ||
    serverSync.phase === "error";
  const launchDisabled =
    !tauriRuntime ||
    !status ||
    !javaAvailable ||
    busy !== null ||
    instanceBusy ||
    phase !== "idle" ||
    syncBlocked ||
    (!accountProfile && !settings.username.trim());
  const handleTitlebarMouseDown = useCallback(
    (event: ReactMouseEvent<HTMLElement>) => {
      if (!tauriRuntime || event.button !== 0) {
        return;
      }

      const target = event.target;
      if (
        target instanceof Element &&
        target.closest(
          "button, a, input, select, textarea, [data-no-drag-region]",
        )
      ) {
        return;
      }

      event.preventDefault();
      const appWindow = getCurrentWindow();
      if (event.detail === 2) {
        void appWindow.toggleMaximize();
      } else {
        void appWindow.startDragging();
      }
    },
    [tauriRuntime],
  );

  return (
    <div
      className={`app-shell${bootReady ? "" : " app-booting"}`}
      aria-busy={!bootReady || busy !== null}
    >
      <header className="topbar" onMouseDown={handleTitlebarMouseDown}>
        <div className="brand">
          <div className="brand-mark" aria-hidden="true">
            <img src={brandIcon} alt="" />
          </div>
          <div>
            <div className="brand-name">Mossbridge</div>
          </div>
        </div>
        <WindowControls enabled={tauriRuntime} />
      </header>

      <main className="dashboard" aria-busy={busy !== null}>
        {updateInfo && !updateDismissed && (
          <div className={`update-banner update-${updateStatus}`} role="status">
            <div className="update-copy">
              <strong>Mossbridge {updateInfo.version} 已发布</strong>
              <span>
                {updateStatus === "installing"
                  ? updateMessage ?? "正在下载并安装更新…"
                  : updateStatus === "error"
                    ? updateMessage ?? "更新失败，请稍后重试"
                    : "安装后会保留实例、账户和游戏文件。"}
              </span>
            </div>
            <button
              className="button button-primary update-action"
              type="button"
              disabled={updateStatus === "installing"}
              onClick={() => void installUpdate()}
            >
              {updateStatus === "installing" ? <Spinner /> : null}
              {updateStatus === "installing" ? "正在更新" : "立即更新"}
            </button>
            <button
              className="text-button"
              type="button"
              disabled={updateStatus === "installing"}
              onClick={() => setUpdateDismissed(true)}
            >
              稍后
            </button>
          </div>
        )}
        <section className="panel hero-panel">
          <div className="hero-copy">
            <div className="eyebrow">
              <span className="eyebrow-line" />
              PRIVATE SERVER
            </div>
            <h1 title={activeInstance?.name}>{activeInstance?.name ?? "好友服务器"}</h1>
            <p className="hero-description">
              检查环境，选好内存，然后直接连接服务器。
            </p>
          </div>

          <div className="hero-center">
            <div className="version-row" aria-label="服务器运行环境">
              <InfoChip
                label="Minecraft"
                value={
                  serverSync.data?.minecraft ??
                  status?.gameVersion ??
                  "1.21.1"
                }
              />
              <InfoChip
                label="Java"
                value={status?.javaVersion ?? "正在检测"}
              />
              <InfoChip
                label="加载器"
                value={
                  serverSync.data?.loader
                    ? `${LOADER_LABELS[serverSync.data.loader.kind]} ${
                        serverSync.data.loader.version
                      }`
                    : "Vanilla"
                }
              />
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

          <div className="hero-server" aria-label="服务器状态">
            <div className="hero-server-top">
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
                <label className="hero-server-address">
                  <span>服务器地址</span>
                  <input
                    type="text"
                    value={settings.server}
                    placeholder={DEFAULT_SERVER_ADDRESS}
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

              <div className="hero-server-live">
                <span
                  className={`server-state-dot server-state-${serverStatus.phase}`}
                />
                <span className="hero-server-state">
                  {serverStatus.phase === "online"
                    ? "在线"
                    : serverStatus.phase === "loading"
                      ? "刷新中"
                      : serverStatus.phase === "offline"
                        ? "离线"
                        : serverStatus.phase === "unsupported"
                          ? "预览"
                          : "等待中"}
                </span>
                <span className="hero-server-count">
                  <strong>{serverStatus.data?.onlinePlayers ?? "—"}</strong>
                  <span>/ {serverStatus.data?.maxPlayers ?? "—"}</span>
                </span>
              </div>
            </div>

            <div className="hero-server-bottom">
              <p
                className={
                  serverStatus.error && serverStatus.phase === "offline"
                    ? "hero-server-motd hero-server-error"
                    : "hero-server-motd"
                }
                title={serverStatus.error ?? serverStatus.data?.motd}
              >
                {serverStatus.error && serverStatus.phase === "offline"
                  ? serverStatus.error
                  : serverStatus.data?.motd ||
                    (serverStatus.phase === "online"
                      ? "服务器没有设置简介"
                      : "正在获取服务器简介")}
              </p>
              <span className="hero-server-meta">
                {serverStatus.data?.versionName ?? "未知版本"} ·{" "}
                {serverStatus.data
                  ? `${serverStatus.data.latencyMs} ms`
                  : "— ms"}
              </span>
              <span
                className={`server-sync-badge sync-${serverSync.phase}`}
                role="status"
                aria-live="polite"
                title={
                  serverSync.data
                    ? `${serverSync.data.name ?? "Mossbridge 服务器"} ${
                        serverSync.data.packVersion ?? ""
                      } · ${serverSync.data.fileCount} 个文件 · ${
                        serverSync.data.manifestUrl ?? ""
                      }`
                    : serverSync.error ?? undefined
                }
              >
                {serverSync.phase === "probing"
                  ? "检查同步"
                  : serverSync.phase === "unsupported"
                    ? "常规服务器"
                    : serverSync.phase === "current"
                      ? "Mossbridge · 已同步"
                      : serverSync.phase === "update"
                        ? "Mossbridge · 需更新"
                        : "同步检查失败"}
              </span>
              <button
                className={`icon-button server-refresh ${
                  serverStatus.phase === "loading" ||
                  serverSync.phase === "probing"
                    ? "is-spinning"
                    : ""
                }`}
                type="button"
                aria-label="刷新服务器状态"
                title="刷新服务器状态"
                disabled={
                  !tauriRuntime ||
                  serverAddressPending ||
                  serverStatus.phase === "loading" ||
                  serverSync.phase === "probing"
                }
                onClick={() => {
                  void refreshServerStatus();
                  void refreshServerSync();
                }}
              >
                <RefreshIcon />
              </button>
            </div>
          </div>

          {serverSync.data?.insecureTransport && (
            <div className="sync-notice sync-notice-info" role="status">
              <WarningIcon />
              <div>
                <strong>更新源使用 HTTP</strong>
                <span>清单和文件未加密，仅建议在可信网络使用。</span>
              </div>
            </div>
          )}

          {serverSync.phase === "update" && serverSync.data && (
            <div className="sync-notice sync-notice-warning" role="status">
              <WarningIcon />
              <div>
                <strong>客户端文件需要更新</strong>
                <span>
                  {serverSync.data.name ?? "Mossbridge 服务器"}
                  {serverSync.data.packVersion
                    ? ` ${serverSync.data.packVersion}`
                    : ""}
                  {" · "}
                  缺失 {serverSync.data.missingFiles} 个，不一致{" "}
                  {serverSync.data.mismatchedFiles} 个，需下载{" "}
                  {formatBytes(serverSync.data.updateBytes)}
                </span>
              </div>
            </div>
          )}

          {serverSync.phase === "error" && (
            <div className="sync-notice sync-notice-error" role="alert">
              <WarningIcon />
              <div>
                <strong>无法完成客户端同步检查</strong>
                <span>{serverSync.error}</span>
              </div>
            </div>
          )}

          <form className="launch-form" onSubmit={handleLaunch}>
            <div className="launch-actions">
              <button
                className="button button-primary"
                type={
                  serverSync.phase === "update" ||
                  serverSync.phase === "error"
                    ? "button"
                    : "submit"
                }
                disabled={
                  serverSync.phase === "update" ||
                  serverSync.phase === "error"
                    ? !tauriRuntime ||
                      serverAddressPending ||
                      busy !== null ||
                      phase !== "idle"
                    : launchDisabled
                }
                onClick={
                  serverSync.phase === "update"
                    ? () => void handleSync()
                    : serverSync.phase === "error"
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
                ) : isRunning ? (
                  <>
                    <Spinner />
                    游戏运行中
                  </>
                ) : serverSync.phase === "probing" ? (
                  <>
                    <Spinner />
                    检查同步
                  </>
                ) : serverSync.phase === "update" ? (
                  <>
                    <DownloadIcon />
                    更新客户端
                  </>
                ) : serverSync.phase === "error" ? (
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
            </div>

            {!javaAvailable && status && (
              <div className="inline-notice">
                <WarningIcon />
                <div className="inline-notice-copy">
                  <span>
                    未检测到 Java {status.javaRequiredMajor}。
                    {status.javaInstallSupported
                      ? "可以由 Mossbridge 自动下载并校验 Temurin JRE。"
                      : "请配置 JAVA_HOME 或 MOSSBRIDGE_JAVA。"}
                  </span>
                  {status.javaError && (
                    <small title={status.javaError}>{status.javaError}</small>
                  )}
                </div>
                {status.javaInstallSupported && (
                  <button
                    className="button button-secondary inline-notice-action"
                    type="button"
                    disabled={busy !== null || phase !== "idle" || instanceBusy}
                    onClick={() => void handleInstallJava()}
                  >
                    {busy === "installingJava" ? (
                      <>
                        <Spinner />
                        正在安装
                      </>
                    ) : (
                      "安装 Java 21"
                    )}
                  </button>
                )}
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
          </div>

          <div className="quick-facts">
            <Fact
              icon={<FolderIcon />}
              label="实例目录"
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
          <section className="panel account-panel">
            <div className="account-head">
              <div className="account-avatar" aria-hidden="true">
                {(accountProfile?.name ?? settings.username)
                  .trim()
                  .slice(0, 1)
                  .toUpperCase() || "M"}
              </div>
              <div className="account-copy">
                <span className="account-kicker">
                  {accountProfile ? "微软账户" : "离线账户"}
                </span>
                {accountProfile ? (
                  <strong className="account-name">
                    {accountProfile.name}
                  </strong>
                ) : (
                  <input
                    className="account-name-input"
                    type="text"
                    aria-label="游戏用户名"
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
                )}
                <span className="account-note">
                  {accountProfile
                    ? "正版账户 · 登录令牌已安全保存"
                    : "本地用户名 · 无需登录"}
                </span>
              </div>
              <span className="account-badge">
                {accountProfile ? "MICROSOFT" : "LOCAL"}
              </span>
            </div>

            {accountProfile ? (
              <div className="account-auth account-auth-connected">
                <span className="account-auth-status">
                  启动时自动刷新微软令牌
                </span>
                <button
                  className="account-auth-link"
                  type="button"
                  disabled={!tauriRuntime || accountBusy || busy !== null}
                  onClick={() => void handleMicrosoftSignOut()}
                >
                  {accountBusy ? "正在退出…" : "退出账号"}
                </button>
              </div>
            ) : (
              <div className="account-auth">
                <button
                  className="account-auth-button"
                  type="button"
                  disabled={
                    !tauriRuntime ||
                    !microsoftConfigured ||
                    accountBusy ||
                    busy !== null
                  }
                  onClick={() => void handleMicrosoftSignIn()}
                >
                  {accountBusy ? "等待浏览器授权…" : "使用微软账户登录"}
                </button>
                <span>
                  {microsoftConfigured
                    ? "正版登录后可进入 online-mode 服务器"
                    : "请在设置中填写 Azure 应用 ID"}
                </span>
              </div>
            )}

            {accountError && (
              <p className="account-error" role="alert">
                {accountError}
              </p>
            )}

            <div className="account-memory">
              <div className="account-memory-head">
                <label htmlFor="memory-allocation">运行内存</label>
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

      {instanceDialogOpen && instanceList && (
        <InstanceDialog
          list={instanceList}
          busy={instanceActionsLocked}
          operationBusy={instanceBusy}
          error={instanceDialogError}
          tauriRuntime={tauriRuntime}
          curseforgeKeyConfigured={status?.curseforgeKeyConfigured ?? false}
          busyMessage={
            busy || phase !== "idle" ? "游戏或任务进行中时不能切换实例" : undefined
          }
          onSwitch={handleSwitchInstance}
          onCreate={handleCreateInstance}
          onInstallPack={handleInstallPackInstance}
          onClose={closeInstanceDialog}
        />
      )}

      {settingsDialogOpen && (
        <SettingsDialog
          settings={settings}
          accountProfile={accountProfile}
          activeInstance={activeInstance}
          status={status}
          javaInstallBusy={busy === "installingJava"}
          javaInstallLocked={busy !== null || instanceBusy || phase !== "idle"}
          javaInstallMessage={javaInstallMessage}
          javaInstallError={javaInstallError}
          appVersion={appVersion}
          hasUpdate={Boolean(updateInfo)}
          updateStatus={updateStatus}
          updateMessage={updateMessage}
          onCheckUpdate={() => void checkUpdates(true)}
          onInstallUpdate={() => void installUpdate()}
          onInstallJava={handleInstallJava}
          onCurseForgeKeyChanged={(configured) =>
            setStatus((current) =>
              current
                ? { ...current, curseforgeKeyConfigured: configured }
                : current,
            )
          }
          onChange={(patch) =>
            setSettings((current) => ({ ...current, ...patch }))
          }
          onClose={closeSettingsDialog}
        />
      )}

      {devicePrompt && (
        <DeviceCodeDialog
          prompt={devicePrompt}
          onClose={() => setDevicePrompt(null)}
        />
      )}

      <footer className="footer">
        <div className="footer-left">
          <div className="footer-tools" role="group" aria-label="快捷操作">
            <button
              className="footer-tool"
              type="button"
              title={`实例管理 · ${
                activeInstance?.name ?? status?.instanceName ?? "好友服务器"
              }`}
              disabled={!instanceList}
              onClick={() => {
                setInstanceDialogError(null);
                setInstanceDialogOpen(true);
              }}
            >
              <LayersIcon />
              <span>实例管理</span>
            </button>
            <button
              className="footer-tool"
              type="button"
              title="打开设置"
              onClick={() => setSettingsDialogOpen(true)}
            >
              <GearIcon />
              <span>设置</span>
            </button>
          </div>
          <span className="footer-version">
            Mossbridge {status?.launcherVersion ?? "0.1.0"} ·
            非官方私人服务器客户端
          </span>
        </div>
        <span>Minecraft 是 Mojang Studios 的商标，本项目与其无隶属关系。</span>
      </footer>

      {bootMounted && (
        <BootScreen
          messages={loadingMessages.current}
          settled={statusSettled}
          leaving={bootReady}
        />
      )}
    </div>
  );
}

function BootScreen({
  messages,
  settled,
  leaving,
}: {
  messages: string[];
  settled: boolean;
  leaving: boolean;
}) {
  const [messageIndex, setMessageIndex] = useState(0);

  useEffect(() => {
    if (settled || messages.length < 2) {
      return;
    }

    const timer = window.setInterval(() => {
      setMessageIndex((current) => (current + 1) % messages.length);
    }, 1_350);
    return () => window.clearInterval(timer);
  }, [messages, settled]);

  const message = settled
    ? "正在完成启动准备"
    : messages[messageIndex % messages.length] ?? "正在准备 Mossbridge";

  return (
    <section
      className={`boot-screen${leaving ? " is-leaving" : ""}`}
      role="status"
      aria-live="polite"
      aria-label="Mossbridge 正在启动"
    >
      <div className="boot-emblem" aria-hidden="true">
        <span className="boot-orbit" />
        <span className="boot-logo">
          <img src={brandIcon} alt="" />
        </span>
      </div>
      <span className="boot-kicker">MOSSBRIDGE</span>
      <p className="boot-message" key={message}>
        {message}
      </p>
      <div className="boot-progress" aria-hidden="true">
        <span />
      </div>
    </section>
  );
}

type WindowAction = "minimize" | "maximize" | "close";

function WindowControls({ enabled }: { enabled: boolean }) {
  const handleWindowAction = async (action: WindowAction) => {
    if (!enabled) {
      return;
    }

    const appWindow = getCurrentWindow();
    try {
      if (action === "minimize") {
        await appWindow.minimize();
      } else if (action === "maximize") {
        await appWindow.toggleMaximize();
      } else {
        await appWindow.close();
      }
    } catch (reason) {
      console.error("窗口操作失败", reason);
    }
  };

  return (
    <div className="window-controls" aria-label="窗口控制">
      <button
        className="window-control"
        type="button"
        aria-label="最小化"
        title="最小化"
        disabled={!enabled}
        onClick={() => void handleWindowAction("minimize")}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path d="M2 6h8" />
        </svg>
      </button>
      <button
        className="window-control"
        type="button"
        aria-label="最大化或还原"
        title="最大化或还原"
        disabled={!enabled}
        onClick={() => void handleWindowAction("maximize")}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <rect x="2.5" y="2.5" width="7" height="7" rx=".5" />
        </svg>
      </button>
      <button
        className="window-control window-control-close"
        type="button"
        aria-label="关闭"
        title="关闭"
        disabled={!enabled}
        onClick={() => void handleWindowAction("close")}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path d="m2.2 2.2 7.6 7.6M9.8 2.2 2.2 9.8" />
        </svg>
      </button>
    </div>
  );
}

function SettingsDialog({
  settings,
  accountProfile,
  activeInstance,
  status,
  javaInstallBusy,
  javaInstallLocked,
  javaInstallMessage,
  javaInstallError,
  appVersion,
  hasUpdate,
  updateStatus,
  updateMessage,
  onInstallJava,
  onCheckUpdate,
  onInstallUpdate,
  onCurseForgeKeyChanged,
  onChange,
  onClose,
}: {
  settings: Settings;
  accountProfile: MinecraftProfile | null;
  activeInstance: GameInstance | null;
  status: LauncherStatus | null;
  javaInstallBusy: boolean;
  javaInstallLocked: boolean;
  javaInstallMessage: string | null;
  javaInstallError: string | null;
  appVersion: string;
  hasUpdate: boolean;
  updateStatus: UpdateStatus;
  updateMessage: string | null;
  onInstallJava: () => Promise<boolean>;
  onCheckUpdate: () => void;
  onInstallUpdate: () => void;
  onCurseForgeKeyChanged: (configured: boolean) => void;
  onChange: (patch: Partial<Settings>) => void;
  onClose: () => void;
}) {
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const [curseforgeKey, setCurseforgeKey] = useState("");
  const [curseforgeBusy, setCurseforgeBusy] = useState<
    "save" | "clear" | null
  >(null);
  const [curseforgeMessage, setCurseforgeMessage] = useState<string | null>(
    null,
  );
  const [curseforgeError, setCurseforgeError] = useState<string | null>(null);
  const curseforgeConfigured = status?.curseforgeKeyConfigured ?? false;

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

  const handleSaveCurseForgeKey = async () => {
    if (curseforgeBusy || !curseforgeKey.trim()) {
      return;
    }

    setCurseforgeBusy("save");
    setCurseforgeMessage(null);
    setCurseforgeError(null);
    try {
      const next = await setCurseForgeApiKey(curseforgeKey.trim());
      setCurseforgeKey("");
      setCurseforgeMessage("API key 已保存到 Windows 凭据管理器");
      onCurseForgeKeyChanged(next.configured);
    } catch (reason) {
      setCurseforgeError(errorMessage(reason));
    } finally {
      setCurseforgeBusy(null);
    }
  };

  const handleClearCurseForgeKey = async () => {
    if (curseforgeBusy || !curseforgeConfigured) {
      return;
    }

    setCurseforgeBusy("clear");
    setCurseforgeMessage(null);
    setCurseforgeError(null);
    try {
      const next = await clearCurseForgeApiKey();
      setCurseforgeMessage("已删除保存的 CurseForge API key");
      onCurseForgeKeyChanged(next.configured);
    } catch (reason) {
      setCurseforgeError(errorMessage(reason));
    } finally {
      setCurseforgeBusy(null);
    }
  };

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
        className="instance-dialog settings-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-dialog-title"
      >
        <header className="instance-dialog-header">
          <div>
            <span className="instance-dialog-kicker">PREFERENCES</span>
            <h2 id="settings-dialog-title">设置</h2>
            <p>
              {activeInstance
                ? `当前实例：${activeInstance.name}`
                : "调整账户、服务器与运行内存"}
            </p>
          </div>
          <button
            ref={closeButtonRef}
            className="pack-dialog-close"
            type="button"
            aria-label="关闭设置"
            onClick={onClose}
          >
            ×
          </button>
        </header>

        <div className="settings-dialog-body">
          <section className="settings-section">
            <div className="settings-section-heading">
              <h3>游戏账户</h3>
              <span>
                {accountProfile
                  ? `微软 · ${accountProfile.name}`
                  : "离线模式"}
              </span>
            </div>
            <label className="settings-field">
              <span>游戏用户名</span>
              <input
                type="text"
                value={settings.username}
                maxLength={16}
                autoComplete="off"
                spellCheck={false}
                onChange={(event) =>
                  onChange({ username: event.target.value })
                }
              />
              <small>
                {accountProfile
                  ? "已登录微软账户，启动时优先使用正版身份；本地昵称仅作为退出账号后的备用。"
                  : "用于多人服务器识别的本地昵称，修改后下次启动生效。"}
              </small>
            </label>
            <label className="settings-field">
              <span>Azure 应用 ID</span>
              <input
                type="text"
                value={settings.oauthClientId}
                maxLength={128}
                autoComplete="off"
                spellCheck={false}
                placeholder="构建已配置时可留空"
                onChange={(event) =>
                  onChange({ oauthClientId: event.target.value.trim() })
                }
              />
              <small>
                用于微软设备码登录的公开应用 ID，不是密钥。留空时使用构建内置值。
              </small>
            </label>
          </section>

          <section className="settings-section">
            <div className="settings-section-heading">
              <h3>服务器</h3>
              <span>仅当前实例</span>
            </div>
            <label className="settings-field">
              <span>服务器地址</span>
              <input
                type="text"
                value={settings.server}
                maxLength={255}
                placeholder={DEFAULT_SERVER_ADDRESS}
                autoComplete="off"
                spellCheck={false}
                onChange={(event) => onChange({ server: event.target.value })}
              />
              <small>切换实例时会保留各自的服务器地址与游戏文件。</small>
            </label>
          </section>

          <section className="settings-section">
            <div className="settings-section-heading">
              <h3>整合包下载</h3>
              <span>
                {curseforgeConfigured
                  ? "CurseForge 已配置"
                  : "CurseForge 未配置"}
              </span>
            </div>
            <div className="settings-field">
              <span>CurseForge API key</span>
              <div className="settings-secret-row">
                <input
                  type="password"
                  value={curseforgeKey}
                  maxLength={256}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={
                    curseforgeConfigured
                      ? "已安全保存，输入新值可替换"
                      : "粘贴个人 CurseForge API key"
                  }
                  disabled={curseforgeBusy !== null}
                  onChange={(event) => setCurseforgeKey(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      void handleSaveCurseForgeKey();
                    }
                  }}
                />
                <button
                  className="button button-secondary"
                  type="button"
                  disabled={
                    curseforgeBusy !== null || !curseforgeKey.trim()
                  }
                  onClick={() => void handleSaveCurseForgeKey()}
                >
                  {curseforgeBusy === "save" ? <Spinner /> : null}
                  保存
                </button>
                <button
                  className="text-button settings-key-clear"
                  type="button"
                  disabled={curseforgeBusy !== null || !curseforgeConfigured}
                  onClick={() => void handleClearCurseForgeKey()}
                >
                  {curseforgeBusy === "clear" ? "清除中" : "清除"}
                </button>
              </div>
              <small>
                仅用于通过 CurseForge 官方 API 解析文件，保存在 Windows
                凭据管理器，不会写入实例或设置文件。也可以设置环境变量
                MOSSBRIDGE_CURSEFORGE_API_KEY。
              </small>
              {curseforgeMessage && (
                <span className="settings-key-message" role="status">
                  {curseforgeMessage}
                </span>
              )}
              {curseforgeError && (
                <span className="settings-install-error" role="alert">
                  {curseforgeError}
                </span>
              )}
            </div>
          </section>

          <section className="settings-section">
            <div className="settings-section-heading">
              <h3>启动器更新</h3>
              <span>v{appVersion}</span>
            </div>
            <div className="settings-update-row">
              <div>
                <strong>
                  {hasUpdate
                    ? "发现新版本"
                    : updateStatus === "current"
                      ? "已是最新版本"
                      : "自动检查已开启"}
                </strong>
                <small>
                  更新从 GitHub Releases 下载并校验签名，不会影响实例、账户和游戏文件。
                </small>
              </div>
              <button
                className="button button-secondary"
                type="button"
                disabled={
                  updateStatus === "checking" || updateStatus === "installing"
                }
                onClick={hasUpdate ? onInstallUpdate : onCheckUpdate}
              >
                {updateStatus === "checking" ? <Spinner /> : null}
                {updateStatus === "installing"
                  ? "正在更新"
                  : hasUpdate
                    ? "安装更新"
                    : updateStatus === "checking"
                      ? "检查中"
                      : "检查更新"}
              </button>
            </div>
            {updateMessage && (
              <span
                className={`settings-update-message${
                  updateStatus === "error" ? " is-error" : ""
                }`}
                role="status"
              >
                {updateMessage}
              </span>
            )}
          </section>

          <section className="settings-section">
            <div className="settings-section-heading">
              <h3>运行内存</h3>
              <output htmlFor="settings-memory">
                {settings.memoryMb} MB
              </output>
            </div>
            <input
              id="settings-memory"
              className="settings-range"
              type="range"
              min={512}
              max={8192}
              step={512}
              value={settings.memoryMb}
              aria-valuetext={`${settings.memoryMb} MB`}
              onChange={(event) =>
                onChange({ memoryMb: Number(event.target.value) })
              }
            />
            <div className="settings-range-labels" aria-hidden="true">
              <span>512 MB</span>
              <span>8 GB</span>
            </div>
          </section>

          <section className="settings-section settings-environment">
            <div className="settings-section-heading">
              <h3>运行环境</h3>
              <span>
                {status
                  ? (status.javaVersion ?? "未检测到 Java")
                  : "正在检测"}
              </span>
            </div>
            <dl>
              <div>
                <dt>实例目录</dt>
                <dd title={activeInstance?.gameRoot ?? status?.dataRoot}>
                  {activeInstance?.gameRoot ?? status?.dataRoot ?? "尚未就绪"}
                </dd>
              </div>
              <div>
                <dt>共享文件</dt>
                <dd title={status?.installRoot}>
                  {status?.installRoot ?? "尚未就绪"}
                </dd>
              </div>
              <div>
                <dt>Java</dt>
                <dd title={status?.javaPath ?? undefined}>
                  {status?.javaPath ??
                    `未检测到可用的 Java ${status?.javaRequiredMajor ?? 21}`}
                </dd>
              </div>
            </dl>
            {status && !status.javaPath && (
              <div className="settings-java-install">
                <p>
                  {status.javaInstallSupported
                    ? "安装器会从 Adoptium 下载 Temurin JRE，并在解压后校验 SHA-256。"
                    : "自动安装当前仅支持 Windows x64；请手动配置 JAVA_HOME 或 MOSSBRIDGE_JAVA。"}
                </p>
                {status.javaInstallSupported && (
                  <button
                    className="button button-secondary settings-install-button"
                    type="button"
                    disabled={javaInstallLocked}
                    onClick={() => void onInstallJava()}
                  >
                    {javaInstallBusy ? (
                      <>
                        <Spinner />
                        正在安装 Java 21
                      </>
                    ) : (
                      "安装 Java 21"
                    )}
                  </button>
                )}
                {javaInstallBusy && javaInstallMessage && (
                  <span className="settings-install-message" role="status">
                    {javaInstallMessage}
                  </span>
                )}
                {javaInstallError && (
                  <span className="settings-install-error" role="alert">
                    {javaInstallError}
                  </span>
                )}
              </div>
            )}
          </section>
        </div>

        <footer className="settings-dialog-footer">
          <span>更改会自动保存，并在下次启动时生效。</span>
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

function DeviceCodeDialog({
  prompt,
  onClose,
}: {
  prompt: DeviceCodePrompt;
  onClose: () => void;
}) {
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const url = prompt.verificationUriComplete ?? prompt.verificationUri;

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
        className="pack-dialog device-code-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="device-code-title"
      >
        <header className="pack-dialog-header">
          <div>
            <span className="instance-dialog-kicker">MICROSOFT SIGN-IN</span>
            <h2 id="device-code-title">在浏览器中完成登录</h2>
            <p>授权完成后，账户卡片会自动更新；此窗口不会显示任何令牌。</p>
          </div>
          <button
            ref={closeButtonRef}
            className="pack-dialog-close"
            type="button"
            aria-label="关闭登录提示"
            onClick={onClose}
          >
            ×
          </button>
        </header>

        <div className="device-code-steps">
          <div className="device-code-step">
            <span>1</span>
            <p>
              打开微软登录页
              <a href={url} target="_blank" rel="noreferrer">
                {url}
              </a>
            </p>
          </div>
          <div className="device-code-step">
            <span>2</span>
            <p>输入下方一次性代码</p>
          </div>
          <strong className="device-code-value" aria-live="polite">
            {prompt.userCode}
          </strong>
          <p className="device-code-note">
            代码约 {Math.ceil(prompt.expiresIn / 60)} 分钟内有效。关闭此窗口不会取消后台登录。
          </p>
        </div>
      </section>
    </div>
  );
}

function InstanceDialog({
  list,
  busy,
  operationBusy,
  error,
  busyMessage,
  tauriRuntime,
  curseforgeKeyConfigured,
  onSwitch,
  onCreate,
  onInstallPack,
  onClose,
}: {
  list: InstanceList;
  busy: boolean;
  operationBusy: boolean;
  error: string | null;
  busyMessage?: string;
  tauriRuntime: boolean;
  curseforgeKeyConfigured: boolean;
  onSwitch: (id: string) => Promise<boolean>;
  onCreate: (name: string, server: string) => Promise<boolean>;
  onInstallPack: (
    request: InstallPackInstanceRequest,
    loaderKind: LoaderKind | null,
  ) => Promise<boolean>;
  onClose: () => void;
}) {
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const [name, setName] = useState("");
  const [server, setServer] = useState("");
  const [cliUrl, setCliUrl] = useState("");
  const [accessKey, setAccessKey] = useState("");
  const [catalog, setCatalog] = useState<PackCatalog | null>(null);
  const [catalogBusy, setCatalogBusy] = useState(false);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [packBusy, setPackBusy] = useState(false);
  const [selectedPack, setSelectedPack] = useState<{
    path: string;
    inspection: PackInspection;
  } | null>(null);
  const [packDialogOpen, setPackDialogOpen] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);
  const [dragActive, setDragActive] = useState(false);
  const [installPending, setInstallPending] = useState(false);
  const [includeUserFiles, setIncludeUserFiles] = useState(false);
  const [exportBusy, setExportBusy] = useState(false);
  const [exportMessage, setExportMessage] = useState<string | null>(null);
  const acceptPackPathRef = useRef<(path: string) => void>(() => undefined);
  const active =
    list.instances.find((instance) => instance.id === list.activeId) ?? null;
  const locked = busy || installPending;
  const closeLocked = operationBusy || installPending;
  const localActionBusy =
    locked ||
    packBusy ||
    catalogBusy ||
    downloadingId !== null ||
    exportBusy;
  const curseforgeBlocked =
    selectedPack?.inspection.format === "curseForge" &&
    !curseforgeKeyConfigured;
  const embeddedServer = selectedPack?.inspection.server?.trim() ?? "";
  const effectiveServer =
    server.trim() || embeddedServer || catalog?.server?.trim() || "";

  useEffect(() => {
    const previousOverflow = document.body.style.overflow;
    document.body.style.overflow = "hidden";
    closeButtonRef.current?.focus();

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !packDialogOpen && !closeLocked) {
        onClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);

    return () => {
      document.body.style.overflow = previousOverflow;
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [closeLocked, onClose, packDialogOpen]);

  const inspectAndSelect = useCallback(
    async (path: string) => {
      if (localActionBusy || !isPackFilePath(path)) {
        return;
      }

      setPackBusy(true);
      setLocalError(null);
      try {
        const inspection = await inspectPack(path);
        setSelectedPack({ path, inspection });
        setName((current) => (current.trim() ? current : inspection.name));
        setServer((current) =>
          current.trim()
            ? current
            : (inspection.server ?? catalog?.server ?? ""),
        );
      } catch (reason) {
        setLocalError(errorMessage(reason));
      } finally {
        setPackBusy(false);
      }
    },
    [catalog?.server, localActionBusy],
  );

  acceptPackPathRef.current = (path) => {
    void inspectAndSelect(path);
  };

  useEffect(() => {
    if (!tauriRuntime) {
      return;
    }

    let disposed = false;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "enter" || event.payload.type === "over") {
          setDragActive(true);
          return;
        }
        if (event.payload.type === "leave") {
          setDragActive(false);
          return;
        }
        if (event.payload.type === "drop") {
          setDragActive(false);
          const path = event.payload.paths.find(isPackFilePath);
          if (path) {
            acceptPackPathRef.current(path);
          } else {
            setLocalError("请拖入 .mrpack 或 .zip 格式的整合包");
          }
        }
      })
      .then((stop) => {
        if (disposed) {
          stop();
        } else {
          unlisten = stop;
        }
      })
      .catch((reason) => {
        console.warn("无法监听文件拖放", reason);
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [tauriRuntime]);

  const handleChoosePack = async () => {
    if (localActionBusy) {
      return;
    }
    try {
      const path = await choosePackFile();
      if (path) {
        await inspectAndSelect(path);
      }
    } catch (reason) {
      setLocalError(errorMessage(reason));
    }
  };

  const handleScanServer = async () => {
    if (localActionBusy || !cliUrl.trim()) {
      return;
    }

    setCatalogBusy(true);
    setLocalError(null);
    try {
      const next = await listServerPacks(cliUrl.trim(), accessKey);
      setCatalog(next);
      if (next.packs.length === 0) {
        setLocalError("服务器没有提供可下载的整合包");
      }
      if (!server.trim() && next.server) {
        setServer(next.server);
      }
    } catch (reason) {
      setCatalog(null);
      setLocalError(serverPackErrorMessage(reason));
    } finally {
      setCatalogBusy(false);
    }
  };

  const handleDownloadPack = async (entry: PackCatalogEntry) => {
    if (localActionBusy) {
      return;
    }

    setDownloadingId(entry.id);
    setLocalError(null);
    try {
      const downloaded = await downloadServerPack(
        cliUrl.trim(),
        accessKey,
        entry.id,
      );
      setSelectedPack({
        path: downloaded.path,
        inspection: downloaded.inspection,
      });
      setName((current) =>
        current.trim() ? current : downloaded.inspection.name,
      );
      setServer((current) =>
        current.trim()
          ? current
          : (downloaded.server ??
            downloaded.inspection.server ??
            catalog?.server ??
            ""),
      );
    } catch (reason) {
      setLocalError(serverPackErrorMessage(reason));
    } finally {
      setDownloadingId(null);
    }
  };

  const handleCreateBlank = () => {
    const trimmedName = name.trim();
    const trimmedServer = effectiveServer;
    if (!localActionBusy && trimmedName && trimmedServer) {
      setLocalError(null);
      void onCreate(trimmedName, trimmedServer);
    }
  };

  const handleInstall = async () => {
    const trimmedName = name.trim();
    const trimmedServer = effectiveServer;
    if (
      localActionBusy ||
      !selectedPack ||
      !selectedPack.inspection.installSupported ||
      curseforgeBlocked ||
      !trimmedName ||
      !trimmedServer
    ) {
      return;
    }

    setLocalError(null);
    setInstallPending(true);
    try {
      await onInstallPack(
        {
          name: trimmedName,
          server: trimmedServer,
          packPath: selectedPack.path,
        },
        selectedPack.inspection.loader?.kind ?? null,
      );
    } finally {
      setInstallPending(false);
    }
  };

  const handleExport = async () => {
    if (localActionBusy || !active) {
      return;
    }

    setLocalError(null);
    setExportMessage(null);
    try {
      const safeName =
        active.name
          .replace(/[\\/:*?"<>|]/g, "-")
          .replace(/\s+/g, " ")
          .trim()
          .slice(0, 80) || "Mossbridge 实例";
      const destination = await choosePackDestination(`${safeName}.mrpack`);
      if (!destination) {
        return;
      }

      setExportBusy(true);
      const report = await exportInstancePack({
        destination,
        includeUserFiles,
      });
      setExportMessage(
        `已导出 ${report.fileCount} 个文件（${formatBytes(report.bytes)}）：${report.path}`,
      );
    } catch (reason) {
      setLocalError(errorMessage(reason));
    } finally {
      setExportBusy(false);
    }
  };

  const loaderLabel = selectedPack
    ? packLoaderLabel(selectedPack.inspection)
    : "Vanilla";
  const visibleError = localError ?? error;

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(event) => {
        if (!closeLocked && event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <section
        className="instance-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="instance-dialog-title"
      >
        <header className="instance-dialog-header">
          <div>
            <span className="instance-dialog-kicker">GAME INSTANCES</span>
            <h2 id="instance-dialog-title">实例管理</h2>
            <p>
              从服务器获取整合包，或拖入本地 .mrpack / .zip 创建独立实例。
            </p>
          </div>
          <button
            ref={closeButtonRef}
            className="pack-dialog-close"
            type="button"
            aria-label="关闭实例管理"
            disabled={closeLocked}
            onClick={onClose}
          >
            ×
          </button>
        </header>

        {busyMessage && (
          <div className="instance-dialog-notice" role="status">
            <Spinner />
            <span>{busyMessage}</span>
          </div>
        )}

        <div className="instance-list" aria-label="已有实例">
          {list.instances.map((instance) => {
            const isActive = instance.id === list.activeId;
            return (
              <button
                className={`instance-row${isActive ? " is-active" : ""}`}
                type="button"
                key={instance.id}
                disabled={localActionBusy}
                title={instance.gameRoot}
                onClick={() => void onSwitch(instance.id)}
              >
                <span className="instance-row-mark" aria-hidden="true">
                  {instance.name.trim().slice(0, 1).toUpperCase() || "M"}
                </span>
                <span className="instance-row-copy">
                  <strong>{instance.name}</strong>
                  <span>{instance.server}</span>
                </span>
                {isActive ? (
                  <span className="instance-active-badge">当前</span>
                ) : (
                  <ChevronRightIcon />
                )}
              </button>
            );
          })}
        </div>

        {active && (
          <section className="instance-export">
            <div className="instance-create-heading">
              <div>
                <h3>导出当前实例</h3>
                <p>
                  将「{active.name}」整理为可重新导入的 .mrpack；默认不含存档与个人设置。
                </p>
              </div>
            </div>
            <div className="instance-export-controls">
              <label className="instance-export-check">
                <input
                  type="checkbox"
                  checked={includeUserFiles}
                  disabled={localActionBusy}
                  onChange={(event) =>
                    setIncludeUserFiles(event.target.checked)
                  }
                />
                <span>包含存档、选项与服务器列表</span>
              </label>
              <button
                className="button button-secondary instance-export-button"
                type="button"
                disabled={localActionBusy}
                onClick={() => void handleExport()}
              >
                {exportBusy ? (
                  <>
                    <Spinner />
                    正在导出
                  </>
                ) : (
                  <>
                    <DownloadIcon />
                    导出 .mrpack
                  </>
                )}
              </button>
            </div>
            {exportMessage && (
              <div className="instance-export-success" role="status">
                <CheckIcon />
                <span>{exportMessage}</span>
              </div>
            )}
          </section>
        )}

        <section className="instance-create">
          <div className="instance-create-heading">
            <div>
              <h3>安装新实例</h3>
              <p>每个实例独立保存服务器地址、mods、配置和存档。</p>
            </div>
            <span>{list.instances.length} / 32</span>
          </div>

          <div className="instance-create-grid">
            <label>
              <span>实例名称</span>
              <input
                type="text"
                value={name}
                maxLength={40}
                placeholder={`例如：${active?.name ?? "朋友的新服"}`}
                autoComplete="off"
                spellCheck={false}
                disabled={locked}
                onChange={(event) => setName(event.target.value)}
              />
            </label>
            <label>
              <span>服务器地址</span>
              <input
                type="text"
                value={server}
                maxLength={255}
                placeholder="play.example.com:25565"
                autoComplete="off"
                spellCheck={false}
                disabled={locked}
                onChange={(event) => setServer(event.target.value)}
              />
              {embeddedServer && (
                <small className="field-hint">
                  已从整合包读取服务器地址：{embeddedServer}
                </small>
              )}
            </label>
          </div>

          <div className="instance-remote">
            <div className="instance-section-label">
              <div>
                <strong>从服务器 CLI 获取</strong>
                <span>HTTP 仅适合内网，公网请使用 HTTPS 反向代理</span>
              </div>
            </div>
            <div className="instance-create-grid instance-cli-grid">
              <label>
                <span>CLI 地址</span>
                <input
                  type="text"
                  value={cliUrl}
                  maxLength={512}
                  placeholder="http://host:35384"
                  autoComplete="off"
                  spellCheck={false}
                  disabled={localActionBusy}
                  onChange={(event) => {
                    setCliUrl(event.target.value);
                    setCatalog(null);
                  }}
                />
              </label>
              <label>
                <span>访问密钥</span>
                <input
                  type="password"
                  value={accessKey}
                  maxLength={512}
                  placeholder="可留空"
                  autoComplete="off"
                  disabled={localActionBusy}
                  onChange={(event) => {
                    setAccessKey(event.target.value);
                    setCatalog(null);
                  }}
                />
              </label>
            </div>
            <button
              className="button button-secondary instance-scan"
              type="button"
              disabled={
                localActionBusy || !cliUrl.trim()
              }
              onClick={() => void handleScanServer()}
            >
              {catalogBusy ? (
                <>
                  <Spinner />
                  正在读取目录
                </>
              ) : (
                <>
                  <RefreshIcon />
                  扫描服务器整合包
                </>
              )}
            </button>

            {catalog && catalog.packs.length > 0 && (
              <div className="pack-catalog" aria-label="服务器整合包目录">
                {catalog.packs.map((entry) => (
                  <div className="pack-catalog-row" key={entry.id}>
                    <span className="pack-catalog-mark" aria-hidden="true">
                      <PackageIcon />
                    </span>
                    <span className="pack-catalog-copy">
                      <strong>{entry.name}</strong>
                      <span>
                        {entry.fileName} · {formatBytes(entry.size)}
                      </span>
                    </span>
                    <button
                      className="pack-catalog-action"
                      type="button"
                      disabled={localActionBusy}
                      aria-label={`下载并选择 ${entry.name}`}
                      onClick={() => void handleDownloadPack(entry)}
                    >
                      {downloadingId === entry.id ? (
                        <>
                          <Spinner />
                          下载中
                        </>
                      ) : (
                        "下载并选择"
                      )}
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>

          <div className="instance-local">
            <div className="instance-section-label">
              <div>
                <strong>或使用本地整合包</strong>
                <span>支持 Modrinth、CurseForge 与完整实例 ZIP</span>
              </div>
            </div>
            <button
              className={`pack-dropzone${dragActive ? " is-dragging" : ""}`}
              type="button"
              disabled={localActionBusy}
              onClick={() => void handleChoosePack()}
            >
              <span className="pack-dropzone-icon" aria-hidden="true">
                {packBusy ? <Spinner /> : <PackageIcon />}
              </span>
              <span>
                <strong>
                  {packBusy
                    ? "正在识别整合包"
                    : selectedPack
                      ? "更换整合包"
                      : "拖入 .mrpack / .zip，或点击选择"}
                </strong>
                <small>文件只会被读取识别，不会执行包内程序</small>
              </span>
            </button>
          </div>

          {selectedPack && (
            <div className="selected-pack">
              <div className="selected-pack-head">
                <div>
                  <span>已选择整合包</span>
                  <strong>
                    {selectedPack.inspection.name}{" "}
                    {selectedPack.inspection.version}
                  </strong>
                </div>
                <button
                  className="text-button"
                  type="button"
                  disabled={locked}
                  onClick={() => setPackDialogOpen(true)}
                >
                  查看识别详情
                </button>
              </div>
              <div className="selected-pack-meta">
                <span>
                  MC {selectedPack.inspection.gameVersion ?? "未声明"}
                </span>
                <span>{loaderLabel}</span>
                {selectedPack.inspection.format === "modrinth" ? (
                  <>
                    <span>{selectedPack.inspection.fileCount} 个文件</span>
                    <span>
                      {formatBytes(selectedPack.inspection.totalDownloadBytes)}
                    </span>
                  </>
                ) : (
                  <>
                    <span>{FORMAT_LABELS[selectedPack.inspection.format]}</span>
                    <span>
                      {selectedPack.inspection.embeddedFileCount} 个包内文件
                    </span>
                    <span>
                      {formatBytes(selectedPack.inspection.embeddedBytes)}
                    </span>
                  </>
                )}
                {selectedPack.inspection.packageCount > 0 && (
                  <span>{selectedPack.inspection.packageCount} 个文件引用</span>
                )}
                <span>{selectedPack.inspection.overrideCount} 个覆盖文件</span>
                {(embeddedServer || catalog?.server) && (
                  <span>服务器 {embeddedServer || catalog?.server}</span>
                )}
              </div>
              {!selectedPack.inspection.installSupported && (
                <div className="selected-pack-blocked">
                  <WarningIcon />
                  <span>
                    {selectedPack.inspection.installBlockedReason ??
                      "当前格式仅支持识别"}
                  </span>
                </div>
              )}
              {curseforgeBlocked && (
                <div className="selected-pack-blocked">
                  <WarningIcon />
                  <span>
                    尚未配置 CurseForge API key。请先在设置中保存，再创建此实例。
                  </span>
                </div>
              )}
            </div>
          )}

          <div className="instance-submit-row">
            <button
              className="button button-primary instance-create-submit"
              type="button"
              disabled={
                localActionBusy ||
                !selectedPack ||
                !selectedPack.inspection.installSupported ||
                curseforgeBlocked ||
                !name.trim() ||
                !effectiveServer
              }
              onClick={() => void handleInstall()}
            >
              {installPending ? (
                <>
                  <Spinner />
                  正在创建并安装
                </>
              ) : (
                <>
                  <DownloadIcon />
                  创建实例并安装
                </>
              )}
            </button>
            <button
              className="text-button instance-blank"
              type="button"
              disabled={localActionBusy || !name.trim() || !server.trim()}
              onClick={handleCreateBlank}
            >
              仅创建空白实例
            </button>
          </div>

          {installPending && (
            <div className="instance-install-progress" role="status">
              <Spinner />
              <span>正在创建实例并安装整合包，请保持启动器开启</span>
            </div>
          )}
        </section>

        {visibleError && (
          <div className="instance-dialog-error" role="alert">
            <WarningIcon />
            <span>{visibleError}</span>
          </div>
        )}
      </section>

      {packDialogOpen && selectedPack && (
        <PackDialog
          inspection={selectedPack.inspection}
          onClose={() => setPackDialogOpen(false)}
        />
      )}
    </div>
  );
}

function serverPackErrorMessage(reason: unknown): string {
  const message = errorMessage(reason);
  if (/401|403|鉴权|unauthor|forbidden/i.test(message)) {
    return "鉴权失败，请检查访问密钥";
  }
  if (/404|not found|没有提供|目录不存在/i.test(message)) {
    return "服务器 CLI 没有提供可用的整合包目录";
  }
  if (/connect|connection|timeout|timed out|网络|连接/i.test(message)) {
    return "无法连接服务器 CLI，请检查地址与端口";
  }
  if (/pack fileName|must end with \.mrpack/i.test(message)) {
    return "服务器 CLI 目录目前只接受 .mrpack；本地 .zip 可直接拖入识别";
  }
  return message;
}

function isPackFilePath(path: string): boolean {
  const lower = path.toLowerCase();
  return lower.endsWith(".mrpack") || lower.endsWith(".zip");
}

function packLoaderLabel(inspection: PackInspection): string {
  if (inspection.loader) {
    return `${LOADER_LABELS[inspection.loader.kind]} ${inspection.loader.version}`;
  }
  if (inspection.missing.includes("loader")) {
    return "加载器未识别";
  }
  return "Vanilla";
}

function missingPackFieldLabel(item: string): string {
  switch (item) {
    case "dependencies.minecraft":
    case "minecraftVersion":
      return "Minecraft 版本";
    case "loader":
      return "加载器";
    case "packVersion":
      return "整合包版本";
    case "name":
      return "整合包名称";
    case "minecraft.libraries":
      return "额外运行库";
    default:
      return item;
  }
}

const FORMAT_LABELS: Record<PackFormat, string> = {
  modrinth: "Modrinth .mrpack",
  curseForge: "CurseForge 整合包",
  multiMc: "MultiMC / Prism 实例",
  completeZip: "完整实例 ZIP",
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

  const loader = packLoaderLabel(inspection);
  const confidence = Math.round(inspection.confidence * 100);
  const missing = inspection.missing.map(missingPackFieldLabel);
  const partial = confidence < 80 || missing.length > 0;
  const isModrinth = inspection.format === "modrinth";
  const hasEmbedded = inspection.embeddedFileCount > 0;
  const topContent = inspection.content.slice(0, 8);
  const hosts = inspection.downloadHosts;
  const hostLabel =
    hosts.length > 4
      ? `${hosts.slice(0, 4).join(", ")} 等 ${hosts.length} 个`
      : hosts.join(", ");
  const sourceLabel = isModrinth
    ? "下载源"
    : inspection.format === "curseForge"
      ? "文件引用"
      : "内容来源";
  const sourceValue = isModrinth
    ? hostLabel || "无远程下载"
    : inspection.format === "curseForge"
      ? "CurseForge projectID / fileID"
      : "ZIP 包内文件";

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

        <div className={`pack-confidence${partial ? " is-partial" : ""}`}>
          <span className="pack-confidence-mark" />
          {partial ? "部分识别" : "已识别"}
          <span>{confidence}% 置信度</span>
        </div>

        <dl className="pack-stats">
          <PackMetric
            label="Minecraft"
            value={inspection.gameVersion ?? "未声明"}
          />
          <PackMetric label="加载器" value={loader} />
          {inspection.server && (
            <PackMetric
              label="服务器"
              value={
                inspection.serverName
                  ? `${inspection.server} · ${inspection.serverName}`
                  : inspection.server
              }
            />
          )}
          {isModrinth && (
            <>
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
            </>
          )}
          {inspection.format === "curseForge" && (
            <PackMetric
              label="CurseForge 引用"
              value={`${inspection.packageCount} 个`}
            />
          )}
          {hasEmbedded && (
            <PackMetric
              label="包内文件"
              value={`${inspection.embeddedFileCount} 个 · ${formatBytes(
                inspection.embeddedBytes,
              )}`}
            />
          )}
          <PackMetric
            label="覆盖文件"
            value={`${inspection.overrideCount} 个`}
          />
        </dl>

        {topContent.length > 0 && (
          <div className="pack-content-row">
            <span>包内内容</span>
            <div className="pack-content-chips">
              {topContent.map((group) => (
                <span key={group.path} title={formatBytes(group.bytes)}>
                  {group.path}
                  <strong>{group.fileCount}</strong>
                </span>
              ))}
              {inspection.content.length > topContent.length && (
                <span>
                  +{inspection.content.length - topContent.length} 项
                </span>
              )}
            </div>
          </div>
        )}

        <div className="pack-source-row">
          <span>{sourceLabel}</span>
          <strong title={isModrinth ? hosts.join(", ") : sourceValue}>
            {sourceValue}
          </strong>
        </div>

        {!inspection.installSupported && (
          <div className="pack-install-blocked">
            <WarningIcon />
            <span>
              {inspection.installBlockedReason ??
                "当前格式仅支持识别，尚未接入安装流程。"}
            </span>
          </div>
        )}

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
            {inspection.installSupported
              ? "确认创建实例后才会读取包内清单并安装客户端文件。识别和安装过程都不会执行包内程序。"
              : "当前版本只读取并展示包内清单，不会解压、执行或写入实例文件。"}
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

function CheckIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="m5 12.5 4.4 4.4L19 7.4" />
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

function ActivityIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 12h4l2.5-6 4 12 2-6H21" />
    </svg>
  );
}

function RefreshIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M20 11a8 8 0 1 0-2.3 5.7M20 5v6h-6" />
    </svg>
  );
}

function GlobeIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="8.5" />
      <path d="M3.8 9h16.4M3.8 15h16.4M12 3.5c2.2 2.3 3.3 5.1 3.3 8.5S14.2 18.2 12 20.5M12 3.5C9.8 5.8 8.7 8.6 8.7 12s1.1 6.2 3.3 8.5" />
    </svg>
  );
}

function LayersIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="m12 3 8 4.5-8 4.5-8-4.5L12 3Z" />
      <path d="m4 12 8 4.5 8-4.5M4 16.5 12 21l8-4.5" />
    </svg>
  );
}

function GearIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="3.1" />
      <path d="M19.2 13.7a7.7 7.7 0 0 0 0-3.4l2-1.5-2-3.4-2.4 1a7.6 7.6 0 0 0-3-1.7L13.5 2h-4l-.3 2.7a7.6 7.6 0 0 0-3 1.7l-2.4-1-2 3.4 2 1.5a7.7 7.7 0 0 0 0 3.4l-2 1.5 2 3.4 2.4-1a7.6 7.6 0 0 0 3 1.7l.3 2.7h4l.3-2.7a7.6 7.6 0 0 0 3-1.7l2.4 1 2-3.4-2-1.5Z" />
    </svg>
  );
}

function ChevronRightIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="m9 6 6 6-6 6" />
    </svg>
  );
}

function PlusIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}
