import type { MouseEvent as ReactMouseEvent, ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { PageId } from "../types";
import {
  ActivityIcon,
  GearIcon,
  HomeIcon,
  LayersIcon,
  PackageIcon,
} from "./Icons";

export interface NavItem {
  id: PageId;
  label: string;
  icon: ReactNode;
  badge?: number;
}

export function primaryNavItems(): NavItem[] {
  return [
    { id: "overview", label: "开始", icon: <HomeIcon /> },
    { id: "instances", label: "实例", icon: <LayersIcon /> },
    { id: "packs", label: "整合包", icon: <PackageIcon /> },
    { id: "activity", label: "下载任务", icon: <ActivityIcon /> },
  ];
}

export function Sidebar({
  activePage,
  onNavigate,
  activityCount,
  updateAvailable,
  instancesCount,
}: {
  activePage: PageId;
  onNavigate: (page: PageId) => void;
  activityCount: number;
  updateAvailable: boolean;
  instancesCount: number;
}) {
  const items = primaryNavItems().map((item) =>
    item.id === "activity"
      ? { ...item, badge: activityCount }
      : item.id === "instances"
        ? { ...item, badge: instancesCount }
        : item,
  );

  return (
    <nav className="sidebar" aria-label="主导航">
      <ul className="sidebar-list">
        {items.map((item) => (
          <li key={item.id}>
            <button
              className={`sidebar-item${activePage === item.id ? " is-active" : ""}`}
              type="button"
              title={item.label}
              aria-label={item.label}
              aria-current={activePage === item.id ? "page" : undefined}
              onClick={() => onNavigate(item.id)}
            >
              <span className="sidebar-item-icon">{item.icon}</span>
              <span className="sidebar-item-label">{item.label}</span>
              {typeof item.badge === "number" && item.badge > 0 ? (
                <span className="sidebar-item-badge">{item.badge}</span>
              ) : null}
            </button>
          </li>
        ))}
      </ul>
      <div className="sidebar-foot">
        <button
          className={`sidebar-item${activePage === "settings" ? " is-active" : ""}`}
          type="button"
          title="设置"
          aria-label="设置"
          aria-current={activePage === "settings" ? "page" : undefined}
          onClick={() => onNavigate("settings")}
        >
          <span className="sidebar-item-icon">
            <GearIcon />
          </span>
          <span className="sidebar-item-label">设置</span>
          {updateAvailable ? (
            <span className="sidebar-item-dot" title="有可用更新" />
          ) : null}
        </button>
      </div>
    </nav>
  );
}

export function handleTitlebarDrag(
  tauriRuntime: boolean,
  event: ReactMouseEvent<HTMLElement>,
) {
  if (!tauriRuntime || event.button !== 0) {
    return;
  }

  const target = event.target;
  if (
    target instanceof Element &&
    target.closest(
      "button, a, input, select, textarea, [data-no-drag-region]",
    )
  ) {
    return;
  }

  event.preventDefault();
  const appWindow = getCurrentWindow();
  if (event.detail === 2) {
    void appWindow.toggleMaximize();
  } else {
    void appWindow.startDragging();
  }
}
