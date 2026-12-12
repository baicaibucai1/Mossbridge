import type { LauncherController } from "../hooks/useLauncherState";
import { formatBytes } from "../lib/format";
import { Spinner } from "./Icons";
import { Notice, Skeleton } from "./Primitives";
import { JavaInstallProgressView } from "./JavaInstallProgress";

export function LaunchNotices({ controller }: { controller: LauncherController }) {
  const {
    serverSync, busy, error, clearError, status, derived, tauriRuntime, handleInstallJava,
    javaInstallProgress, javaInstallError, instanceError, clearInstanceError,
  } = controller;
  const sync = serverSync.data;
  return (
    <div className="launch-notices">
      {instanceError && (
        <Notice tone="danger" title="实例操作失败"
          action={<button type="button" className="text-button" onClick={clearInstanceError}>知道了</button>}>
          {instanceError}
        </Notice>
      )}
      {sync?.insecureTransport && (
        <Notice tone="info" title="更新源使用 HTTP">
          清单和文件未加密，仅建议在可信网络使用。
        </Notice>
      )}
      {serverSync.phase === "update" && sync && (
        <Notice tone="warning" title="客户端文件需要更新">
          {sync.name ?? "Mossbridge 服务器"}{sync.packVersion ? ` ${sync.packVersion}` : ""} · 缺失 {sync.missingFiles} 个，
          不一致 {sync.mismatchedFiles} 个，需下载 {formatBytes(sync.updateBytes)}
        </Notice>
      )}
      {serverSync.phase === "error" && (
        <Notice tone="danger" title="无法完成客户端同步检查">{serverSync.error}</Notice>
      )}
      {!status && !controller.statusSettled && (
        <div className="boot-skeleton" aria-busy="true">
          <Skeleton rows={2} />
          <span className="visually-hidden">正在读取启动器状态</span>
        </div>
      )}
      {tauriRuntime && status && !derived.javaAvailable && (
        <Notice tone="warning" title={`未检测到 Java ${status.javaRequiredMajor}`}
          action={status.javaInstallSupported && (
            <button type="button" className="button button-secondary" disabled={derived.instanceActionsLocked}
              onClick={() => void handleInstallJava()}>
              {busy === "installingJava" ? <><Spinner />正在安装</> : "下载便携 Java 21"}
            </button>
          )}>
          {status.javaInstallSupported
            ? "仅下载最小 Temurin JRE 运行时，免安装系统组件，下载后自动校验。"
            : "请配置 JAVA_HOME 或 MOSSBRIDGE_JAVA。"}
          {status.javaError && <span className="notice-detail">{status.javaError}</span>}
          <JavaInstallProgressView progress={javaInstallProgress} />
          {javaInstallError && <span className="notice-detail" role="alert">{javaInstallError}</span>}
        </Notice>
      )}
      {error && (
        <Notice tone="danger" title="操作失败"
          action={<button type="button" className="text-button" onClick={clearError}>知道了</button>}>
          {error}
        </Notice>
      )}
    </div>
  );
}
