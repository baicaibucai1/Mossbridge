import { useState } from "react";
import type { GameInstance } from "../api";
import type { LauncherController } from "../hooks/useLauncherState";
import { LOADER_LABELS } from "../lib/format";
import { InstanceThumbnail, PostcardEditor } from "../components/PostcardEditor";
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
    instanceError,
    clearInstanceError,
    handleSwitchInstance,
    tauriRuntime,
  } = controller;

  const [pendingId, setPendingId] = useState<string | null>(null);
  const [coverTarget, setCoverTarget] = useState<GameInstance | null>(null);
  const instances = instanceList?.instances ?? [];
  const locked = controller.derived.instanceActionsLocked;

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
        title="实例库"
        description="选择实例切换服务器，或单独设置它的封面和寄语。"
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
          可以切换示例实例和编辑封面。创建实例或启动游戏请使用桌面应用。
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
                <li key={instance.id} className="instance-row-wrap">
                  <button
                    className={`instance-row${isActive ? " is-active" : ""}`}
                    type="button"
                    disabled={locked || (pendingId !== null && !isPending)}
                    title={instance.gameRoot}
                    aria-current={isActive ? "true" : undefined}
                    onClick={() => void handleSwitch(instance.id)}
                  >
                    <InstanceThumbnail id={instance.id} />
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
                  <div className="instance-row-tools">
                    <button type="button" className="text-button" onClick={() => setCoverTarget(instance)}>
                      编辑封面
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </SectionCard>

      {coverTarget && <PostcardEditor instance={coverTarget} onClose={() => setCoverTarget(null)} />}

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

    </div>
  );
}
