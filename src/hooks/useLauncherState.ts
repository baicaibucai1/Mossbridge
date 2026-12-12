import { useCallback, useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check as checkForUpdate, type Update } from "@tauri-apps/plugin-updater";
import {
  applyServerSync,
  checkServerSync,
  createInstance,
  getAccountStatus,
  getInstances,
  getLauncherStatus,
  getServerStatus,
  getSystemMemory,
  installJava,
  installPackInstance,
  isTauriRuntime,
  launchGame,
  listServerAccounts,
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
  type ServerAccountList,
  type ServerAccountView,
  type StageKind,
  type StageLevel,
  type StagePayload,
  type SystemMemory,
} from "../api";
import {
  DEFAULT_SERVER_ADDRESS,
  SERVER_ADDRESS_DEBOUNCE_MS,
  SERVER_REFRESH_INTERVAL_MS,
  SERVER_SYNC_REFRESH_INTERVAL_MS,
} from "../launcher-config";
import { currentTime, errorMessage, formatBytes } from "../lib/format";
import {
  loadSettings,
  persistSettings,
  resolveMemoryMb,
} from "../lib/settings";
import type {
  ActivityEntry,
  BusyState,
  GamePhase,
  JavaInstallProgress,
  ServerStatusState,
  ServerSyncState,
  Settings,
  UpdateStatus,
} from "../types";

export const STAGE_LABELS: Record<StageKind, string> = {
  checking: "环境检查",
  downloading: "下载依赖",
  installing: "安装加载器",
  preparing: "准备客户端",
  launching: "启动进程",
  running: "游戏运行",
  exited: "进程退出",
  error: "发生错误",
};

const MAX_ACTIVITY_ENTRIES = 60;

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
    stage === "installing" ||
    stage === "preparing"
  ) {
    return "checking";
  }
  if (stage === "launching") {
    return "launching";
  }
  return null;
}

export interface LauncherController {
  tauriRuntime: boolean;
  status: LauncherStatus | null;
  statusSettled: boolean;
  accountStatus: AccountStatus;
  accountBusy: boolean;
  accountError: string | null;
  devicePrompt: DeviceCodePrompt | null;
  dismissDevicePrompt: () => void;
  settings: Settings;
  updateSettings: (patch: Partial<Settings>) => void;
  appVersion: string;
  updateInfo: Update | null;
  updateStatus: UpdateStatus;
  updateMessage: string | null;
  updateDismissed: boolean;
  dismissUpdate: () => void;
  checkUpdates: (manual: boolean) => Promise<void>;
  installUpdate: () => Promise<void>;
  activities: ActivityEntry[];
  clearActivities: () => void;
  busy: BusyState;
  phase: GamePhase;
  error: string | null;
  clearError: () => void;
  setError: (message: string | null) => void;
  pid: number | null;
  serverStatus: ServerStatusState;
  serverSync: ServerSyncState;
  instanceList: InstanceList | null;
  activeInstance: GameInstance | null;
  instanceBusy: boolean;
  instanceError: string | null;
  clearInstanceError: () => void;
  serverAccounts: ServerAccountList;
  serverAccount: ServerAccountView | null;
  refreshServerAccounts: () => Promise<void>;
  javaInstallProgress: JavaInstallProgress | null;
  javaInstallError: string | null;
  systemMemory: SystemMemory | null;
  activeServerAddress: string;
  serverAddressPending: boolean;
  refreshServerStatus: (addressOverride?: string) => Promise<void>;
  refreshServerSync: (addressOverride?: string) => Promise<void>;
  handleSync: () => Promise<void>;
  handleLaunch: () => Promise<void>;
  handleInstallJava: () => Promise<boolean>;
  handleMicrosoftSignIn: () => Promise<void>;
  handleMicrosoftSignOut: () => Promise<void>;
  handleSwitchInstance: (id: string) => Promise<boolean>;
  handleCreateInstance: (name: string, server: string) => Promise<boolean>;
  handleInstallPackInstance: (
    request: InstallPackInstanceRequest,
    loaderKind: LoaderKind | null,
  ) => Promise<boolean>;
  setCurseForgeConfigured: (configured: boolean) => void;
  derived: {
    javaAvailable: boolean;
    isRunning: boolean;
    instanceActionsLocked: boolean;
    syncBlocked: boolean;
    launchDisabled: boolean;
    microsoftConfigured: boolean;
  };
}

export function useLauncherState(): LauncherController {
  const tauriRuntime = isTauriRuntime();
  const nextActivityId = useRef(1);
  const [status, setStatus] = useState<LauncherStatus | null>(null);
  const [statusSettled, setStatusSettled] = useState(false);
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
  const [appVersion, setAppVersion] = useState("0.1.3");
  const [updateInfo, setUpdateInfo] = useState<Update | null>(null);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>("idle");
  const [updateMessage, setUpdateMessage] = useState<string | null>(null);
  const [updateDismissed, setUpdateDismissed] = useState(false);
  const [activities, setActivities] = useState<ActivityEntry[]>([]);
  const [busy, setBusy] = useState<BusyState>(null);
  const [phase, setPhase] = useState<GamePhase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [pid, setPid] = useState<number | null>(null);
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
  const [instanceBusy, setInstanceBusy] = useState(false);
  const [instanceError, setInstanceError] = useState<string | null>(null);
  const [serverAccounts, setServerAccounts] = useState<ServerAccountList>({
    activeCliUrl: null,
    accounts: [],
  });
  const [javaInstallProgress, setJavaInstallProgress] =
    useState<JavaInstallProgress | null>(null);
  const [javaInstallError, setJavaInstallError] = useState<string | null>(null);
  const [systemMemory, setSystemMemory] = useState<SystemMemory | null>(null);

  const initialSettings = useRef(loadSettings());
  const serverRequestId = useRef(0);
  const syncRequestId = useRef(0);
  const instanceOperationActive = useRef(false);
  const javaInstallActive = useRef(false);

  const accountProfile = accountStatus.profile;
  const microsoftConfigured =
    accountStatus.configured || Boolean(settings.oauthClientId.trim());
  const activeServerAddress =
    settings.server.trim() || DEFAULT_SERVER_ADDRESS;
  const [debouncedServerAddress, setDebouncedServerAddress] = useState(
    activeServerAddress,
  );
  const serverAddressPending = activeServerAddress !== debouncedServerAddress;
  const activeInstance =
    instanceList?.instances.find(
      (instance) => instance.id === instanceList.activeId,
    ) ?? null;
  const activeInstanceServer = activeInstance?.server.trim().toLowerCase();
  const serverAccount =
    serverAccounts.accounts.find((account) =>
      activeInstanceServer
        ? account.server?.trim().toLowerCase() === activeInstanceServer
        : account.cliUrl === serverAccounts.activeCliUrl,
    ) ?? null;

  const pushActivity = useCallback(
    (stage: StageKind, message: string, level: StageLevel = "info") => {
      const entry: ActivityEntry = {
        id: nextActivityId.current++,
        time: currentTime(),
        stage,
        message,
        level,
      };
      setActivities((current) =>
        [entry, ...current].slice(0, MAX_ACTIVITY_ENTRIES),
      );
    },
    [],
  );

  const clearActivities = useCallback(() => setActivities([]), []);
  const clearError = useCallback(() => setError(null), []);
  const clearInstanceError = useCallback(() => setInstanceError(null), []);
  const dismissDevicePrompt = useCallback(() => setDevicePrompt(null), []);
  const dismissUpdate = useCallback(() => setUpdateDismissed(true), []);
  const updateSettings = useCallback((patch: Partial<Settings>) => {
    setSettings((current) => ({ ...current, ...patch }));
  }, []);
  const setCurseForgeConfigured = useCallback((configured: boolean) => {
    setStatus((current) =>
      current ? { ...current, curseforgeKeyConfigured: configured } : current,
    );
  }, []);

  // --- updater -------------------------------------------------------------
  const checkUpdates = useCallback(
    async (manual: boolean) => {
      if (!tauriRuntime) {
        if (manual) {
          setUpdateStatus("error");
          setUpdateMessage("更新检查需要在桌面应用中使用");
        }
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
          pushActivity(
            "checking",
            `发现 Mossbridge ${update.version} 更新`,
            "warning",
          );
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
    [pushActivity, tauriRuntime],
  );

  const installUpdate = useCallback(async () => {
    if (!updateInfo || updateStatus === "installing") {
      return;
    }
    setUpdateStatus("installing");
    setUpdateMessage("正在下载并安装更新，完成后启动器会自动重启…");
    pushActivity("downloading", `正在安装 Mossbridge ${updateInfo.version}`);
    try {
      await updateInfo.downloadAndInstall();
      await relaunch();
    } catch (reason) {
      setUpdateStatus("error");
      setUpdateMessage(errorMessage(reason));
      pushActivity("error", errorMessage(reason), "error");
    }
  }, [pushActivity, updateInfo, updateStatus]);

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

  // --- initial loads -------------------------------------------------------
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

    const refreshSystemMemory = () => {
      void getSystemMemory()
        .then((next) => {
          if (!cancelled) {
            setSystemMemory(next);
          }
        })
        .catch(() => undefined);
    };
    refreshSystemMemory();
    const timer = window.setInterval(refreshSystemMemory, 60_000);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, []);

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

  const refreshServerAccounts = useCallback(async () => {
    try {
      setServerAccounts(await listServerAccounts());
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }, []);

  useEffect(() => {
    void refreshServerAccounts();
  }, [refreshServerAccounts]);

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
    const timer = window.setTimeout(() => {
      setDebouncedServerAddress(activeServerAddress);
    }, SERVER_ADDRESS_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [activeServerAddress]);

  // --- server status / sync ------------------------------------------------
  const refreshServerStatus = useCallback(
    async (addressOverride?: string) => {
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
    },
    [debouncedServerAddress, tauriRuntime],
  );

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

  const refreshServerSync = useCallback(
    async (addressOverride?: string) => {
      if (!tauriRuntime) {
        setServerSync({ phase: "unsupported", data: null, error: null });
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
    },
    [debouncedServerAddress, tauriRuntime],
  );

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
    persistSettings(settings);
  }, [settings]);

  // --- backend events ------------------------------------------------------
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
        setJavaInstallProgress(payload);
        if (payload.phase === "complete") {
          setJavaInstallError(null);
        }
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
        pushActivity("preparing", `已登录微软账号 ${profile.name}`, "success");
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

  // --- instance operations -------------------------------------------------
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

  const handleSwitchInstance = useCallback(
    async (id: string): Promise<boolean> => {
      if (instanceBusy || serverAddressPending) {
        return false;
      }
      if (id === activeInstance?.id) {
        return true;
      }
      if (busy || phase !== "idle") {
        setInstanceError("游戏运行或任务进行中时不能切换实例");
        return false;
      }

      setInstanceBusy(true);
      instanceOperationActive.current = true;
      setInstanceError(null);
      try {
        const next = await switchInstance(id);
        setInstanceList((current) =>
          current ? withActiveInstance(current, next) : current,
        );
        await adoptInstance(next);
        return true;
      } catch (reason) {
        setInstanceError(errorMessage(reason));
        return false;
      } finally {
        instanceOperationActive.current = false;
        setPhase("idle");
        setInstanceBusy(false);
      }
    },
    [
      activeInstance?.id,
      adoptInstance,
      busy,
      instanceBusy,
      phase,
      serverAddressPending,
    ],
  );

  const handleCreateInstance = useCallback(
    async (name: string, server: string): Promise<boolean> => {
      if (!tauriRuntime || instanceBusy) {
        return false;
      }
      if (busy || phase !== "idle") {
        setInstanceError("游戏运行或任务进行中时不能创建实例");
        return false;
      }

      setInstanceBusy(true);
      instanceOperationActive.current = true;
      setInstanceError(null);
      try {
        const next = await createInstance({ name, server });
        setInstanceList((current) =>
          current ? withActiveInstance(current, next) : current,
        );
        await adoptInstance(next);
        pushActivity("preparing", `已创建实例「${next.name}」`, "success");
        return true;
      } catch (reason) {
        setInstanceError(errorMessage(reason));
        return false;
      } finally {
        instanceOperationActive.current = false;
        setPhase("idle");
        setInstanceBusy(false);
      }
    },
    [adoptInstance, busy, instanceBusy, phase, pushActivity, tauriRuntime],
  );

  const handleInstallPackInstance = useCallback(
    async (
      request: InstallPackInstanceRequest,
      loaderKind: LoaderKind | null,
    ): Promise<boolean> => {
      if (!tauriRuntime || instanceBusy) {
        return false;
      }
      if (busy || phase !== "idle") {
        setInstanceError("游戏运行或任务进行中时不能安装整合包");
        return false;
      }

      setInstanceBusy(true);
      instanceOperationActive.current = true;
      setInstanceError(null);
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
            ? `实例「${next.name}」的客户端文件已安装；首次启动将自动安装 ${loaderKind} 运行时`
            : `实例「${next.name}」已创建，整合包安装完成`,
          "success",
        );
        return true;
      } catch (reason) {
        setInstanceError(errorMessage(reason));
        return false;
      } finally {
        instanceOperationActive.current = false;
        setPhase("idle");
        setInstanceBusy(false);
      }
    },
    [adoptInstance, busy, instanceBusy, phase, pushActivity, tauriRuntime],
  );

  // --- launch / sync / java / account --------------------------------------
  const handleLaunch = useCallback(async () => {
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

    const username = (
      serverAccount?.account.playerName ??
      accountProfile?.name ??
      settings.username
    ).trim();
    if (!username) {
      setError("请输入游戏用户名");
      return;
    }

    setBusy("launching");
    setPhase("checking");
    setError(null);
    pushActivity(
      "checking",
      `正在为 ${username} 准备游戏环境`,
    );

    try {
      const result = await launchGame({
        username,
        memoryMb: resolveMemoryMb(
          settings,
          systemMemory?.totalMb,
          systemMemory?.availableMb,
        ),
        server: activeServerAddress || null,
        width: 1280,
        height: 720,
        language: settings.language,
        mouseSensitivity: settings.mouseSensitivity,
        masterVolume: settings.masterVolume,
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
  }, [
    accountProfile?.name,
    activeServerAddress,
    busy,
    instanceBusy,
    phase,
    pushActivity,
    serverAddressPending,
    serverSync.phase,
    serverAccount?.account.playerName,
    settings,
    systemMemory,
    tauriRuntime,
  ]);

  const handleSync = useCallback(async () => {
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
        `已更新 ${result.updatedFiles} 个文件（${formatBytes(result.downloadedBytes)}），跳过 ${result.skippedFiles} 个一致文件`,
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
  }, [
    busy,
    debouncedServerAddress,
    instanceBusy,
    phase,
    pushActivity,
    refreshServerSync,
    tauriRuntime,
  ]);

  const handleInstallJava = useCallback(async (): Promise<boolean> => {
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
    setJavaInstallProgress({
      phase: "metadata",
      message: "正在获取 Temurin Java 21 运行时信息",
      downloadedBytes: null,
      totalBytes: null,
    });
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
      setStatus((current) => ({
        ...(refreshed ?? current ?? {
          launcherVersion: appVersion,
          dataRoot: "",
          installRoot: "",
          instanceId: activeInstance?.id ?? "",
          instanceName: activeInstance?.name ?? "",
          instanceServer: activeInstance?.server ?? activeServerAddress,
          instanceAutoJoin: activeInstance?.autoJoin ?? true,
          javaPath: null,
          javaVersion: null,
          javaError: null,
          javaRequiredMajor: 21,
          javaInstallSupported: true,
          gameVersion: activeInstance?.minecraftVersion ?? "1.21.1",
          curseforgeKeyConfigured: false,
        }),
        javaPath: refreshed?.javaPath ?? result.path,
        javaVersion: refreshed?.javaVersion ?? result.version,
        javaError: null,
      }));
      setJavaInstallProgress({
        phase: "complete",
        message: `Java ${result.version} 已安装并完成校验`,
        downloadedBytes: null,
        totalBytes: null,
      });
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
      setJavaInstallProgress(null);
      pushActivity("error", message, "error");
      return false;
    } finally {
      javaInstallActive.current = false;
      setPhase("idle");
      setBusy(null);
    }
  }, [
    activeInstance,
    activeServerAddress,
    appVersion,
    busy,
    instanceBusy,
    phase,
    pushActivity,
    tauriRuntime,
  ]);

  const handleMicrosoftSignIn = useCallback(async () => {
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
  }, [
    accountBusy,
    busy,
    instanceBusy,
    pushActivity,
    settings.oauthClientId,
    tauriRuntime,
  ]);

  const handleMicrosoftSignOut = useCallback(async () => {
    if (!tauriRuntime || accountBusy || busy !== null) {
      return;
    }

    setAccountBusy(true);
    setAccountError(null);
    try {
      await signOutMicrosoft();
      setAccountStatus((current) => ({ ...current, profile: null }));
      setDevicePrompt(null);
      pushActivity(
        "preparing",
        "已退出微软账号，将使用离线用户名",
        "warning",
      );
    } catch (reason) {
      const message = errorMessage(reason);
      setAccountError(message);
      pushActivity("error", message, "error");
    } finally {
      setAccountBusy(false);
    }
  }, [accountBusy, busy, pushActivity, tauriRuntime]);

  const javaAvailable = Boolean(status?.javaPath);
  const isRunning = phase === "running";
  const instanceActionsLocked =
    instanceBusy || busy !== null || phase !== "idle" || serverAddressPending;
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
    (!serverAccount && !accountProfile && !settings.username.trim());

  return {
    tauriRuntime,
    status,
    statusSettled,
    accountStatus,
    accountBusy,
    accountError,
    devicePrompt,
    dismissDevicePrompt,
    settings,
    updateSettings,
    appVersion,
    updateInfo,
    updateStatus,
    updateMessage,
    updateDismissed,
    dismissUpdate,
    checkUpdates,
    installUpdate,
    activities,
    clearActivities,
    busy,
    phase,
    error,
    clearError,
    setError,
    pid,
    serverStatus,
    serverSync,
    instanceList,
    activeInstance,
    instanceBusy,
    instanceError,
    clearInstanceError,
    serverAccounts,
    serverAccount,
    refreshServerAccounts,
    javaInstallProgress,
    javaInstallError,
    systemMemory,
    activeServerAddress,
    serverAddressPending,
    refreshServerStatus,
    refreshServerSync,
    handleSync,
    handleLaunch,
    handleInstallJava,
    handleMicrosoftSignIn,
    handleMicrosoftSignOut,
    handleSwitchInstance,
    handleCreateInstance,
    handleInstallPackInstance,
    setCurseForgeConfigured,
    derived: {
      javaAvailable,
      isRunning,
      instanceActionsLocked,
      syncBlocked,
      launchDisabled,
      microsoftConfigured,
    },
  };
}
