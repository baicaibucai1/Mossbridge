import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export interface LauncherStatus {
  launcherVersion: string;
  dataRoot: string;
  javaPath: string | null;
  javaVersion: string | null;
  gameVersion: string;
}

export interface PreparedGame {
  installed: boolean;
  version: string;
  dataRoot: string;
}

export interface LaunchRequest {
  username: string;
  memoryMb: number;
  server: string | null;
  width: number;
  height: number;
}

export interface LaunchStarted {
  pid: number;
}

export interface ServerStatus {
  host: string;
  port: number;
  motd: string;
  onlinePlayers: number;
  maxPlayers: number;
  playerNames: string[];
  versionName: string | null;
  protocol: number | null;
  latencyMs: number;
  favicon: string | null;
}

export interface ServerSyncStatus {
  supported: boolean;
  manifestUrl: string | null;
  insecureTransport: boolean;
  name: string | null;
  packVersion: string | null;
  revision: string | null;
  minecraft: string | null;
  loader: PackLoader | null;
  fileCount: number;
  missingFiles: number;
  mismatchedFiles: number;
  updateBytes: number;
}

export interface ServerSyncApplied {
  revision: string;
  updatedFiles: number;
  skippedFiles: number;
  downloadedBytes: number;
}

export type PackFormat = "modrinth";
export type LoaderKind =
  | "vanilla"
  | "fabric"
  | "quilt"
  | "forge"
  | "neoForge";

export interface PackLoader {
  kind: LoaderKind;
  version: string;
}

export interface PackInspection {
  path: string;
  fileName: string;
  format: PackFormat;
  name: string;
  version: string;
  gameVersion: string | null;
  loader: PackLoader | null;
  fileCount: number;
  clientFileCount: number;
  hashedFileCount: number;
  totalDownloadBytes: number;
  overrideCount: number;
  downloadHosts: string[];
  confidence: number;
  missing: string[];
  warnings: string[];
}

export type StageKind =
  | "checking"
  | "downloading"
  | "preparing"
  | "launching"
  | "running"
  | "exited"
  | "error";

export type StageLevel = "info" | "success" | "warning" | "error";

export interface StagePayload {
  stage: StageKind;
  message: string;
  level: StageLevel;
}

export interface ExitedPayload {
  code: number | null;
  success: boolean;
}

interface LauncherEventHandlers {
  onStage: (payload: StagePayload) => void;
  onExited: (payload: ExitedPayload) => void;
}

const demoStatus: LauncherStatus = {
  launcherVersion: "0.1.0",
  dataRoot: "浏览器预览模式",
  javaPath: null,
  javaVersion: null,
  gameVersion: "1.21.1",
};

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

export async function getLauncherStatus(): Promise<LauncherStatus> {
  if (!isTauriRuntime()) {
    return demoStatus;
  }

  return invoke<LauncherStatus>("get_launcher_status");
}

export async function prepareGame(): Promise<PreparedGame> {
  if (!isTauriRuntime()) {
    throw new Error("安装功能需要在桌面应用中使用");
  }

  return invoke<PreparedGame>("prepare_game");
}

export async function choosePackFile(): Promise<string | null> {
  if (!isTauriRuntime()) {
    throw new Error("整合包识别需要在桌面应用中使用");
  }

  const selected = await open({
    title: "选择 Minecraft 整合包",
    multiple: false,
    directory: false,
    filters: [
      {
        name: "Modrinth 整合包 (.mrpack)",
        extensions: ["mrpack"],
      },
    ],
  });

  return typeof selected === "string" ? selected : null;
}

export async function inspectPack(path: string): Promise<PackInspection> {
  if (!isTauriRuntime()) {
    throw new Error("整合包识别需要在桌面应用中使用");
  }

  return invoke<PackInspection>("inspect_pack_file", { path });
}

export async function getServerStatus(
  address: string,
): Promise<ServerStatus> {
  if (!isTauriRuntime()) {
    throw new Error("服务器状态需要在桌面应用中使用");
  }

  return invoke<ServerStatus>("get_server_status", { address });
}

export async function checkServerSync(
  address: string,
): Promise<ServerSyncStatus> {
  if (!isTauriRuntime()) {
    throw new Error("服务器同步检查需要在桌面应用中使用");
  }

  return invoke<ServerSyncStatus>("check_server_sync", { address });
}

export async function applyServerSync(
  address: string,
): Promise<ServerSyncApplied> {
  if (!isTauriRuntime()) {
    throw new Error("服务器同步需要在桌面应用中使用");
  }

  return invoke<ServerSyncApplied>("apply_server_sync", { address });
}

export async function launchGame(
  request: LaunchRequest,
): Promise<LaunchStarted> {
  if (!isTauriRuntime()) {
    throw new Error("启动功能需要在桌面应用中使用");
  }

  return invoke<LaunchStarted>("launch_game", { request });
}

export async function subscribeToLauncherEvents(
  handlers: LauncherEventHandlers,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }

  const unlisteners: UnlistenFn[] = await Promise.all([
    listen<StagePayload>("launcher://stage", (event) => {
      handlers.onStage(event.payload);
    }),
    listen<ExitedPayload>("launcher://exited", (event) => {
      handlers.onExited(event.payload);
    }),
  ]);

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
