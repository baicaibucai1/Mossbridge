import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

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
