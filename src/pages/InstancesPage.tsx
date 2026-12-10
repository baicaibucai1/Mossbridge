import { useState } from "react";
import type { LauncherController } from "../hooks/useLauncherState";
import { instanceInitial, LOADER_LABELS } from "../lib/format";
import {
  ChevronRightIcon,
  FolderIcon,
  LayersIcon,
  PackageIcon,
  PlusIcon,
  ServerIcon,
} from "../components/Icons";
import {
  EmptyState,
  Notice,
  PageHeader,
  SectionCard,
  StatusBadge,
} from "../components/Primitives";
import type { PageId } from "../types";

export function InstancesPage({
  controller,
  onNavigate,
}: {
  controller: LauncherController;
  onNavigate: (page: PageId) => void;
}) {
  const {
    instanceList,
    activeInstance,
    instanceBusy,
    instanceError,
    clearInstanceError,
    handleSwitchInstance,
    tauriRuntime,
    busy,
    phase,
  } = controller;

  const [pendingId, setPendingId] = useState<string | null>(null);
  const instances = instanceList?.instances ?? [];
  const locked = instanceBusy || busy !== null || phase !== "idle";

  const handleSwitch = async (id: string) => {
    if (id === activeInstance?.id || pendingId) {
      return;
    }
    setPendingId(id);
    clearInstanceError();
    try {
      await handleSwitchInstance(id);
    } finally {
      setPendingId(null);
    }
  };

  return (
    <div className="page page-instances">
      <PageHeader
        kicker="INSTANCES"
        title="实例"
        description="每个实例独立保存服务器地址、mods、配置和存档。切换实例会立即刷新服务器状态与同步检查。"
        actions={
          <button
            className="button button-primary"
            type="button"
            onClick={() => onNavigate("packs")}
          >
            <PlusIcon />
            创建实例
          </button>
        }
      />

      {!tauriRuntime ? (
        <Notice tone="info" title="浏览器预览模式">
          示例数据仅用于展示布局，切换与创建实例需要在桌面应用中完成。
        </Notice>
      ) : null}

      {locked ? (
        <Notice tone="warning" title="当前任务进行中">
          游戏运行或任务进行中时不能切换实例。
        </Notice>
      ) : null}

      {instanceError ? (
        <Notice
          tone="danger"
          title="实例操作失败"
          role="alert"
          action={
            <button
              className="text-button"
              type="button"
              onClick={clearInstanceError}
            >
              知道了
            </button>
          }
        >
          {instanceError}
        </Notice>
      ) : null}

      <SectionCard
        title="已有实例"
        description={
          instances.length > 0
            ? `共 ${instances.length} 个实例 · 上限 32 个`
            : "尚未创建任何实例"
        }
        icon={<LayersIcon />}
      >
        {instances.length === 0 ? (
          <EmptyState
            title="还没有实例"
            description="从整合包创建第一个实例，或在整合包页导入服务器目录。"
            icon={<PackageIcon />}
            action={
              <button
                className="button button-secondary"
                type="button"
                onClick={() => onNavigate("packs")}
              >
                前往整合包
              </button>
            }
          />
        ) : (
          <ul className="instance-list">
            {instances.map((instance) => {
              const isActive = instance.id === instanceList?.activeId;
              const isPending = pendingId === instance.id;
              return (
                <li key={instance.id}>
                  <button
                    className={`instance-row${isActive ? " is-active" : ""}`}
                    type="button"
                    disabled={locked || (pendingId !== null && !isPending)}
                    title={instance.gameRoot}
                    aria-current={isActive ? "true" : undefined}
                    onClick={() => void handleSwitch(instance.id)}
                  >
                    <span className="instance-row-mark" aria-hidden="true">
                      {instanceInitial(instance.name)}
                    </span>
                    <span className="instance-row-copy">
                      <strong>{instance.name}</strong>
                      <span className="instance-row-meta">
                        <ServerIcon />
                        {instance.server}
                      </span>
                      <span className="instance-row-meta">
                        <FolderIcon />
                        {instance.minecraftVersion ?? "未声明版本"}
                        {instance.loader
                          ? ` · ${LOADER_LABELS[instance.loader.kind]} ${instance.loader.version}`
                          : " · Vanilla"}
                        {instance.autoJoin ? " · 自动进入" : " · 启动到主界面"}
                      </span>
                    </span>
                    {isActive ? (
                      <StatusBadge tone="success" label="当前" />
                    ) : isPending ? (
                      <StatusBadge tone="info" label="切换中" pulse />
                    ) : (
                      <span className="instance-row-action">
                        切换
                        <ChevronRightIcon />
                      </span>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </SectionCard>

      {activeInstance ? (
        <SectionCard
          title="当前实例详情"
          description={activeInstance.name}
          icon={<FolderIcon />}
          actions={
            <button
              className="text-button"
              type="button"
              onClick={() => onNavigate("settings")}
            >
              修改服务器地址
            </button>
          }
        >
          <dl className="key-value-list">
            <div className="key-value-row">
              <dt>服务器</dt>
              <dd>{activeInstance.server}</dd>
            </div>
            <div className="key-value-row">
              <dt>游戏版本</dt>
              <dd>{activeInstance.minecraftVersion ?? "未声明"}</dd>
            </div>
            <div className="key-value-row">
              <dt>加载器</dt>
              <dd>
                {activeInstance.loader
                  ? `${LOADER_LABELS[activeInstance.loader.kind]} ${activeInstance.loader.version}`
                  : "Vanilla"}
              </dd>
            </div>
            <div className="key-value-row">
              <dt>启动行为</dt>
              <dd>
                {activeInstance.autoJoin ? "启动后自动进入服务器" : "启动到主界面"}
              </dd>
            </div>
            <div className="key-value-row">
              <dt>实例目录</dt>
              <dd title={activeInstance.gameRoot}>{activeInstance.gameRoot}</dd>
            </div>
          </dl>
        </SectionCard>
      ) : null}

      <Notice tone="info" title="删除与重命名">
        当前后端尚未提供删除或重命名实例的命令，因此这里只提供切换与创建。删除实例需要先在 Rust 侧注册对应
        command。
      </Notice>
    </div>
  );
}
