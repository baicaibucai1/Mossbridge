import {
  formatBytes,
  FORMAT_LABELS,
  missingPackFieldLabel,
  packLoaderLabel,
} from "../lib/format";
import type { PackInspection } from "../api";
import { WarningIcon } from "./Icons";
import { Notice, StatusBadge } from "./Primitives";

export function PackInspectionPanel({
  inspection,
  compact = false,
}: {
  inspection: PackInspection;
  compact?: boolean;
}) {
  const loader = packLoaderLabel(inspection);
  const confidence = Math.round(inspection.confidence * 100);
  const missing = inspection.missing.map(missingPackFieldLabel);
  const partial = confidence < 80 || missing.length > 0;
  const isModrinth = inspection.format === "modrinth";
  const hasEmbedded = inspection.embeddedFileCount > 0;
  const topContent = inspection.content.slice(0, compact ? 4 : 8);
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

  const metrics: Array<{ label: string; value: string }> = [
    { label: "Minecraft", value: inspection.gameVersion ?? "未声明" },
    { label: "加载器", value: loader },
  ];
  if (inspection.server) {
    metrics.push({
      label: "服务器",
      value: inspection.serverName
        ? `${inspection.server} · ${inspection.serverName}`
        : inspection.server,
    });
  }
  if (isModrinth) {
    metrics.push({
      label: "远程文件",
      value: `${inspection.fileCount} 个 · ${formatBytes(
        inspection.totalDownloadBytes,
      )}`,
    });
    metrics.push({
      label: "客户端可用",
      value: `${inspection.clientFileCount} / ${inspection.fileCount}`,
    });
    metrics.push({
      label: "哈希校验",
      value: `${inspection.hashedFileCount} / ${inspection.fileCount}`,
    });
  }
  if (inspection.format === "curseForge") {
    metrics.push({
      label: "CurseForge 引用",
      value: `${inspection.packageCount} 个`,
    });
  }
  if (hasEmbedded) {
    metrics.push({
      label: "包内文件",
      value: `${inspection.embeddedFileCount} 个 · ${formatBytes(
        inspection.embeddedBytes,
      )}`,
    });
  }
  metrics.push({
    label: "覆盖文件",
    value: `${inspection.overrideCount} 个`,
  });

  return (
    <div className="pack-inspection">
      <div className="pack-inspection-head">
        <div>
          <span className="pack-format-badge">
            {FORMAT_LABELS[inspection.format]}
          </span>
          <h3>
            {inspection.name}{" "}
            <span className="pack-inspection-version">{inspection.version}</span>
          </h3>
          <p className="pack-inspection-file" title={inspection.path}>
            {inspection.fileName}
          </p>
        </div>
        <StatusBadge
          tone={partial ? "warning" : "success"}
          label={partial ? `部分识别 ${confidence}%` : `已识别 ${confidence}%`}
        />
      </div>

      <dl className="pack-metrics">
        {metrics.map((metric) => (
          <div className="pack-metric" key={metric.label}>
            <dt>{metric.label}</dt>
            <dd>{metric.value}</dd>
          </div>
        ))}
      </dl>

      {topContent.length > 0 ? (
        <div className="pack-content-row">
          <span>包内内容</span>
          <div className="pack-content-chips">
            {topContent.map((group) => (
              <span key={group.path} title={formatBytes(group.bytes)}>
                {group.path}
                <strong>{group.fileCount}</strong>
              </span>
            ))}
            {inspection.content.length > topContent.length ? (
              <span>+{inspection.content.length - topContent.length} 项</span>
            ) : null}
          </div>
        </div>
      ) : null}

      <div className="pack-source-row">
        <span>{sourceLabel}</span>
        <strong title={isModrinth ? hosts.join(", ") : sourceValue}>
          {sourceValue}
        </strong>
      </div>

      {!inspection.installSupported ? (
        <Notice tone="danger" title="当前包无法安装">
          {inspection.installBlockedReason ?? "当前格式仅支持识别，尚未接入安装流程。"}
        </Notice>
      ) : null}

      {missing.length > 0 ? (
        <div className="pack-missing">
          <span>待确认</span>
          <p>{missing.join("、")}</p>
        </div>
      ) : null}

      {inspection.warnings.length > 0 ? (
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
      ) : null}

      <p className="pack-inspection-note">
        {inspection.installSupported
          ? "确认创建实例后才会读取包内清单并安装客户端文件。识别和安装过程都不会执行包内程序。"
          : "当前版本只读取并展示包内清单，不会解压、执行或写入实例文件。"}
      </p>
    </div>
  );
}
