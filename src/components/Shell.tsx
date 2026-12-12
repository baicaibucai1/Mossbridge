import type { MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { LauncherController } from "../hooks/useLauncherState";
import type { PageId } from "../types";
import { Brand } from "./Brand";
import { DownloadIcon, GearIcon, HomeIcon, LayersIcon, PackageIcon } from "./Icons";
import { ServerAccountAvatar } from "./ServerAccountPanel";
import { WindowControls } from "./WindowControls";

const navigation = [
  { id: "instances", label: "实例库", icon: LayersIcon },
  { id: "packs", label: "整合包", icon: PackageIcon },
  { id: "activity", label: "下载任务", icon: DownloadIcon },
  { id: "settings", label: "设置", icon: GearIcon },
] as const;

export function LauncherHeader({ controller, page, onNavigate }: {
  controller: LauncherController;
  page: PageId;
  onNavigate: (page: PageId) => void;
}) {
  const { tauriRuntime, accountStatus, settings, serverAccount, updateInfo } = controller;
  const activeTaskCount = controller.busy || controller.derived.isRunning ? 1 : 0;
  const name = serverAccount?.account.playerName ?? accountStatus.profile?.name ?? settings.username;

  function drag(event: MouseEvent<HTMLElement>) {
    if (!tauriRuntime || event.button !== 0 ||
      (event.target instanceof Element && event.target.closest("button, [data-no-drag-region]"))) return;
    event.preventDefault();
    const window = getCurrentWindow();
    if (event.detail === 2) void window.toggleMaximize();
    else void window.startDragging();
  }

  return (
    <header className="app-header" onMouseDown={drag}>
      {tauriRuntime && <WindowControls enabled />}
      <div className="header-content">
        <button className="home-link" type="button" onClick={() => onNavigate("overview")}
          aria-label="Mossbridge 首页" title="返回首页" aria-current={page === "overview" ? "page" : undefined}>
          <Brand />
        </button>
        <nav className="top-nav" aria-label="主导航">
          {page !== "overview" && (
            <button type="button" className="nav-item" title="首页" aria-label="首页" onClick={() => onNavigate("overview")}>
              <HomeIcon />
            </button>
          )}
          {navigation.map(({ id, label, icon: Icon }) => (
            <button className="nav-item" key={id} type="button" aria-label={label} title={label}
              aria-current={page === id ? "page" : undefined} onClick={() => onNavigate(id)}>
              <Icon />
              {(id === "instances" || id === "packs") && <span className="nav-label">{label}</span>}
              {id === "activity" && activeTaskCount > 0 && <span className="nav-count">{activeTaskCount}</span>}
              {id === "settings" && updateInfo && <span className="nav-dot" title="有可用更新" />}
            </button>
          ))}
          <button className="nav-item account-link" type="button" onClick={() => onNavigate("account")}
            aria-label="账户" title={`账户 · ${name || "未命名玩家"}`} aria-current={page === "account" ? "page" : undefined}>
            {serverAccount?.account.skin ? <ServerAccountAvatar account={serverAccount} /> : (
              <svg className="player-portrait" viewBox="0 0 8 8" shapeRendering="crispEdges" aria-hidden="true">
                <path fill="#292622" d="M0 0h8v8H0z"/>
                <path fill="#49392c" d="M1 1h1v1H1zm2 0h3v1H3zM1 2h6v2H1z"/>
                <path fill="#ffbd81" d="M0 4h1V3h2v1h2V3h2v1h1v3H7v1H1V7H0z"/>
                <path fill="#151515" d="M1 5h1v1H1zm5 0h1v1H6z"/>
                <path fill="#db783f" d="M3 6h2v1H3z"/>
              </svg>
            )}
            <span className="player-name">{name || "未命名玩家"}</span>
          </button>
        </nav>
      </div>
    </header>
  );
}
