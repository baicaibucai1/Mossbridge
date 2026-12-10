import type { JavaInstallProgress } from "../types";
import { formatBytes } from "../lib/format";
import { ProgressBar } from "./Primitives";

export function JavaInstallProgressView({
  progress,
}: {
  progress: JavaInstallProgress | null;
}) {
  if (!progress) {
    return null;
  }

  const downloaded = progress.downloadedBytes;
  const total = progress.totalBytes;
  const hasBytes =
    typeof downloaded === "number" &&
    typeof total === "number" &&
    total > 0;
  const value =
    progress.phase === "complete"
      ? 100
      : hasBytes
        ? ((downloaded as number) / (total as number)) * 100
        : null;
  const detail = hasBytes
    ? `${formatBytes(downloaded as number)} / ${formatBytes(total as number)}`
    : null;

  return (
    <div className="java-progress" role="status">
      <span className="java-progress-message">{progress.message}</span>
      <ProgressBar
        value={value}
        label="Java 安装进度"
        indeterminate={value === null}
      />
      {detail ? <span className="java-progress-bytes">{detail}</span> : null}
    </div>
  );
}
