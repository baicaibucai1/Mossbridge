import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export interface LauncherStatus {
  launcherVersion: string;
  dataRoot: string;
  installRoot: string;
  instanceId: string;
  instanceName: string;
  instanceServer: string;
  instanceAutoJoin: boolean;
  javaPath: string | null;
  javaVersion: string | null;
  javaError: string | null;
  javaRequiredMajor: number;
  javaInstallSupported: boolean;
  gameVersion: string;
  curseforgeKeyConfigured: boolean;
}

export interface SystemMemory {
  totalMb: number;
  availableMb: number;
}

export interface JavaInstallResult {
  path: string;
  version: string;
  major: number;
}

export interface PreparedGame {
  installed: boolean;
  version: string;
  dataRoot: string;
  installRoot: string;
}

export interface GameInstance {
  id: string;
  name: string;
  server: string;
  gameRoot: string;
  minecraftVersion: string | null;
  loader: PackLoader | null;
  autoJoin: boolean;
  active: boolean;
}

export interface InstanceList {
  activeId: string;
  installRoot: string;
  instances: GameInstance[];
}

export interface CreateInstanceRequest {
  name: string;
  server: string;
  autoJoin?: boolean;
  minecraftVersion?: string | null;
  loader?: PackLoader | null;
}

export interface LaunchRequest {
  username: string;
  memoryMb: number;
  server: string | null;
  width: number;
  height: number;
  language: string;
  mouseSensitivity: number;
  masterVolume: number;
  clientId?: string | null;
}

export interface LaunchStarted {
  pid: number;
}

export interface MinecraftProfile {
  id: string;
  name: string;
}

export interface AccountStatus {
  configured: boolean;
  profile: MinecraftProfile | null;
}

export type AccountMode = "offline" | "managed" | "mixed";
export type SkinModel = "classic" | "slim";

export interface AccountSkin {
  hash: string;
  model: SkinModel;
  url: string;
  updatedAt: number;
}

export interface ServerAccountIdentity {
  accountId: string;
  playerName: string;
  playerUuid: string;
  skin: AccountSkin | null;
  createdAt: number;
  updatedAt: number;
}

export interface AccountServerConfig {
  schemaVersion: number;
  mode: AccountMode;
  server: string | null;
  enrollmentRequiresKey: boolean;
  skinMaxBytes: number;
}

export interface ServerAccountView {
  cliUrl: string;
  server: string | null;
  mode: AccountMode;
  account: ServerAccountIdentity;
  deviceName: string;
  lastUsedAt: number;
  active: boolean;
}

export interface ServerAccountList {
  activeCliUrl: string | null;
  accounts: ServerAccountView[];
}

export interface ServerAccountConnection {
  config: AccountServerConfig;
  accessKeyConfigured: boolean;
  existingAccount: ServerAccountView | null;
}

export interface EnrollServerAccountResult {
  account: ServerAccountView;
  recoveryCode: string;
}

export interface DeviceCodePrompt {
  userCode: string;
  verificationUri: string;
  verificationUriComplete: string | null;
  expiresIn: number;
  interval: number;
  message: string;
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
  autoJoin: boolean | null;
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

export type PackFormat =
  | "modrinth"
  | "curseForge"
  | "multiMc"
  | "completeZip";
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

export interface PackContent {
  path: string;
  fileCount: number;
  bytes: number;
}

export interface PackInspection {
  path: string;
  fileName: string;
  format: PackFormat;
  name: string;
  version: string;
  gameVersion: string | null;
  loader: PackLoader | null;
  server: string | null;
  serverName: string | null;
  autoJoin: boolean;
  fileCount: number;
  clientFileCount: number;
  hashedFileCount: number;
  totalDownloadBytes: number;
  overrideCount: number;
  downloadHosts: string[];
  packageCount: number;
  embeddedFileCount: number;
  embeddedBytes: number;
  content: PackContent[];
  installSupported: boolean;
  installBlockedReason: string | null;
  confidence: number;
  missing: string[];
  warnings: string[];
}

export interface PackCatalogEntry {
  id: string;
  name: string;
  fileName: string;
  size: number;
  sha256: string;
  downloadUrl: string;
}

export interface PackCatalog {
  schemaVersion: number;
  server: string | null;
  packs: PackCatalogEntry[];
}

export interface CurseForgeKeyStatus {
  configured: boolean;
}

export interface PackExportReport {
  fileCount: number;
  bytes: number;
  path: string;
}

export interface ExportInstanceRequest {
  destination: string;
  includeUserFiles: boolean;
}

export interface ServerPackDownload {
  path: string;
  inspection: PackInspection;
  server: string | null;
}

export interface InstallPackInstanceRequest {
  name: string;
  server?: string | null;
  packPath: string;
}

export type StageKind =
  | "checking"
  | "downloading"
  | "installing"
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

export interface JavaInstallPayload {
  phase: "metadata" | "downloading" | "complete";
  message: string;
  downloadedBytes: number | null;
  totalBytes: number | null;
}

interface LauncherEventHandlers {
  onStage: (payload: StagePayload) => void;
  onExited: (payload: ExitedPayload) => void;
  onJavaInstall: (payload: JavaInstallPayload) => void;
  onAuthDeviceCode: (payload: DeviceCodePrompt) => void;
  onAccountChanged: (payload: MinecraftProfile) => void;
}

const demoStatus: LauncherStatus = {
  launcherVersion: "0.1.3",
  dataRoot: "浏览器预览模式",
  installRoot: "浏览器预览模式",
  instanceId: "default",
  instanceName: "松林生存服",
  instanceServer: "play.example.com:25565",
  instanceAutoJoin: true,
  javaPath: null,
  javaVersion: null,
  javaError: "浏览器预览模式不会探测本机 Java",
  javaRequiredMajor: 21,
  javaInstallSupported: true,
  gameVersion: "1.21.1",
  curseforgeKeyConfigured: false,
};

const demoSystemMemory: SystemMemory = {
  totalMb: 16 * 1024,
  availableMb: 10 * 1024,
};

const demoBase: GameInstance = {
  id: "default",
  name: demoStatus.instanceName,
  server: demoStatus.instanceServer,
  gameRoot: demoStatus.dataRoot,
  minecraftVersion: demoStatus.gameVersion,
  loader: { kind: "neoForge", version: "21.1.268" },
  autoJoin: true,
  active: true,
};

const demoInstances: InstanceList = {
  activeId: demoBase.id,
  installRoot: demoStatus.installRoot,
  instances: [
    demoBase,
    {
      ...demoBase, id: "preview-valley", name: "河谷建筑社", server: "valley.example.com:25565",
      minecraftVersion: "1.20.4", loader: { kind: "fabric", version: "0.15.7" }, active: false,
    },
    {
      ...demoBase, id: "preview-birch", name: "白桦原野", server: "birch.example.com:25565",
      minecraftVersion: "1.21.4", loader: null, active: false,
    },
  ],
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

export async function installJava(): Promise<JavaInstallResult> {
  if (!isTauriRuntime()) {
    throw new Error("Java 安装需要在桌面应用中使用");
  }

  return invoke<JavaInstallResult>("install_java");
}

export async function getSystemMemory(): Promise<SystemMemory> {
  if (!isTauriRuntime()) {
    return demoSystemMemory;
  }

  return invoke<SystemMemory>("get_system_memory");
}

export async function getAccountStatus(): Promise<AccountStatus> {
  if (!isTauriRuntime()) {
    return { configured: false, profile: null };
  }

  return invoke<AccountStatus>("get_account_status");
}

export async function signInMicrosoft(
  clientId?: string | null,
): Promise<MinecraftProfile> {
  if (!isTauriRuntime()) {
    throw new Error("微软登录需要在桌面应用中使用");
  }

  return invoke<MinecraftProfile>("sign_in_microsoft", {
    clientId: clientId ?? null,
  });
}

export async function refreshMicrosoftAccount(): Promise<MinecraftProfile> {
  if (!isTauriRuntime()) {
    throw new Error("微软账号刷新需要在桌面应用中使用");
  }

  return invoke<MinecraftProfile>("refresh_microsoft_account");
}

export async function signOutMicrosoft(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }

  await invoke("sign_out_microsoft");
}

export async function listServerAccounts(): Promise<ServerAccountList> {
  if (!isTauriRuntime()) {
    return { activeCliUrl: null, accounts: [] };
  }

  return invoke<ServerAccountList>("list_server_accounts");
}

export async function connectServerAccount(
  cliUrl: string,
  accessKey: string | null,
): Promise<ServerAccountConnection> {
  if (!isTauriRuntime()) {
    throw new Error("服务器账户需要在桌面应用中连接");
  }

  return invoke<ServerAccountConnection>("connect_server_account", {
    cliUrl,
    accessKey,
  });
}

export async function enrollServerAccount(
  cliUrl: string,
  playerName: string,
  deviceName?: string | null,
): Promise<EnrollServerAccountResult> {
  if (!isTauriRuntime()) {
    throw new Error("服务器账户登记需要在桌面应用中完成");
  }

  return invoke<EnrollServerAccountResult>("enroll_server_account", {
    cliUrl,
    playerName,
    deviceName: deviceName ?? null,
  });
}

export async function rebindServerAccount(
  cliUrl: string,
  recoveryCode: string,
  deviceName?: string | null,
): Promise<ServerAccountView> {
  if (!isTauriRuntime()) {
    throw new Error("服务器账户换绑需要在桌面应用中完成");
  }

  return invoke<ServerAccountView>("rebind_server_account", {
    cliUrl,
    recoveryCode,
    deviceName: deviceName ?? null,
  });
}

export async function refreshServerAccount(
  cliUrl: string,
): Promise<ServerAccountView> {
  if (!isTauriRuntime()) {
    throw new Error("服务器账户刷新需要在桌面应用中完成");
  }

  return invoke<ServerAccountView>("refresh_server_account", { cliUrl });
}

export async function renameServerAccount(
  cliUrl: string,
  playerName: string,
): Promise<ServerAccountView> {
  if (!isTauriRuntime()) {
    throw new Error("服务器账户改名需要在桌面应用中完成");
  }

  return invoke<ServerAccountView>("rename_server_account", {
    cliUrl,
    playerName,
  });
}

export async function uploadServerAccountSkin(
  cliUrl: string,
  path: string,
  model: SkinModel,
): Promise<ServerAccountView> {
  if (!isTauriRuntime()) {
    throw new Error("皮肤上传需要在桌面应用中完成");
  }

  return invoke<ServerAccountView>("upload_server_account_skin", {
    cliUrl,
    path,
    model,
  });
}

export async function deleteServerAccountSkin(
  cliUrl: string,
): Promise<ServerAccountView> {
  if (!isTauriRuntime()) {
    throw new Error("皮肤管理需要在桌面应用中完成");
  }

  return invoke<ServerAccountView>("delete_server_account_skin", { cliUrl });
}

export async function deleteServerAccount(cliUrl: string): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }

  await invoke("delete_server_account", { cliUrl });
}

export async function setActiveServerAccount(cliUrl: string): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }

  await invoke("set_active_server_account", { cliUrl });
}

export async function getServerAccountSkin(
  cliUrl: string,
): Promise<Uint8Array> {
  if (!isTauriRuntime()) {
    throw new Error("皮肤预览需要在桌面应用中加载");
  }

  const bytes = await invoke<number[]>("get_server_account_skin", { cliUrl });
  return Uint8Array.from(bytes);
}

export async function getInstances(): Promise<InstanceList> {
  if (!isTauriRuntime()) {
    return demoInstances;
  }

  return invoke<InstanceList>("get_instances");
}

export async function getCurseForgeKeyStatus(): Promise<CurseForgeKeyStatus> {
  if (!isTauriRuntime()) {
    return { configured: false };
  }

  return invoke<CurseForgeKeyStatus>("get_curseforge_key_status");
}

export async function setCurseForgeApiKey(
  key: string,
): Promise<CurseForgeKeyStatus> {
  if (!isTauriRuntime()) {
    throw new Error("CurseForge API key 需要在桌面应用中保存");
  }

  return invoke<CurseForgeKeyStatus>("set_curseforge_api_key", { key });
}

export async function clearCurseForgeApiKey(): Promise<CurseForgeKeyStatus> {
  if (!isTauriRuntime()) {
    return { configured: false };
  }

  return invoke<CurseForgeKeyStatus>("clear_curseforge_api_key");
}

export async function switchInstance(id: string): Promise<GameInstance> {
  if (!isTauriRuntime()) {
    const next = demoInstances.instances.find((item) => item.id === id);
    if (!next) throw new Error("示例实例不存在");
    return { ...next, active: true };
  }

  return invoke<GameInstance>("switch_instance", { id });
}

export async function createInstance(
  request: CreateInstanceRequest,
): Promise<GameInstance> {
  if (!isTauriRuntime()) {
    throw new Error("创建实例需要在桌面应用中使用");
  }

  return invoke<GameInstance>("create_instance", { request });
}

export async function updateInstanceServer(
  server: string,
): Promise<GameInstance> {
  if (!isTauriRuntime()) {
    return {
      ...demoInstances.instances[0],
      server,
    };
  }

  return invoke<GameInstance>("update_instance_server", { server });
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
        name: "Minecraft 整合包 (.mrpack, .zip)",
        extensions: ["mrpack", "zip"],
      },
    ],
  });

  return typeof selected === "string" ? selected : null;
}

export async function chooseSkinFile(): Promise<string | null> {
  if (!isTauriRuntime()) {
    throw new Error("皮肤选择需要在桌面应用中使用");
  }

  const selected = await open({
    title: "选择 Minecraft 皮肤",
    multiple: false,
    directory: false,
    filters: [{ name: "Minecraft 皮肤 (.png)", extensions: ["png"] }],
  });

  return typeof selected === "string" ? selected : null;
}

export async function choosePackDestination(
  defaultName: string,
): Promise<string | null> {
  if (!isTauriRuntime()) {
    throw new Error("整合包导出需要在桌面应用中使用");
  }

  const selected = await save({
    title: "导出整合包",
    defaultPath: defaultName,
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

export async function exportInstancePack(
  request: ExportInstanceRequest,
): Promise<PackExportReport> {
  if (!isTauriRuntime()) {
    throw new Error("整合包导出需要在桌面应用中使用");
  }

  return invoke<PackExportReport>("export_instance_pack", { request });
}

export async function listServerPacks(
  baseUrl: string,
  accessKey: string,
): Promise<PackCatalog> {
  if (!isTauriRuntime()) {
    throw new Error("服务器整合包目录需要在桌面应用中使用");
  }

  return invoke<PackCatalog>("list_server_packs", { baseUrl, accessKey });
}

export async function downloadServerPack(
  baseUrl: string,
  accessKey: string,
  packId: string,
): Promise<ServerPackDownload> {
  if (!isTauriRuntime()) {
    throw new Error("下载服务器整合包需要在桌面应用中使用");
  }

  return invoke<ServerPackDownload>("download_server_pack", {
    baseUrl,
    accessKey,
    packId,
  });
}

export async function installPackInstance(
  request: InstallPackInstanceRequest,
): Promise<GameInstance> {
  if (!isTauriRuntime()) {
    throw new Error("安装整合包需要在桌面应用中使用");
  }

  return invoke<GameInstance>("install_pack_instance", { request });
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
    listen<JavaInstallPayload>("launcher://java-install", (event) => {
      handlers.onJavaInstall(event.payload);
    }),
    listen<DeviceCodePrompt>("launcher://auth-device-code", (event) => {
      handlers.onAuthDeviceCode(event.payload);
    }),
    listen<MinecraftProfile>("launcher://account-changed", (event) => {
      handlers.onAccountChanged(event.payload);
    }),
  ]);

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
