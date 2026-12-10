import { useEffect, useMemo, useRef, useState } from "react";
import { useLauncherState } from "./hooks/useLauncherState";
import { loadLoadingMessages } from "./launcher-config";
import { handleTitlebarDrag, Sidebar } from "./components/Shell";
import { BootScreen } from "./components/BootScreen";
import { DeviceCodeDialog } from "./components/DeviceCodeDialog";
import { UpdateBanner } from "./components/UpdateBanner";
import { WindowControls } from "./components/WindowControls";
import { SidebarAccountCard } from "./components/SidebarAccount";
import { OverviewPage } from "./pages/OverviewPage";
import { InstancesPage } from "./pages/InstancesPage";
import { PacksPage } from "./pages/PacksPage";
import { ActivityPage } from "./pages/ActivityPage";
import { SettingsPage } from "./pages/SettingsPage";
import { AccountPage } from "./pages/AccountPage";
import type { PageId } from "./types";
import { BOOT_MIN_DURATION_MS } from "./launcher-config";

export default function App() {
  const controller = useLauncherState();
  const [page, setPage] = useState<PageId>("overview");
  const [bootReady, setBootReady] = useState(false);
  const [bootMounted, setBootMounted] = useState(true);
  const bootStartedAt = useRef(performance.now());
  const loadingMessages = useRef(loadLoadingMessages());
  const mainRef = useRef<HTMLElement>(null);

  const { statusSettled, busy, tauriRuntime } = controller;

  useEffect(() => {
    if (!statusSettled) {
      return;
    }

    let cancelled = false;
    const completeBoot = async () => {
      const elapsed = performance.now() - bootStartedAt.current;
      const remaining = Math.max(0, BOOT_MIN_DURATION_MS - elapsed);
      if (remaining > 0) {
        await new Promise((resolve) => window.setTimeout(resolve, remaining));
      }
      try {
        await document.fonts?.ready;
      } catch {
        // Font readiness is best effort.
      }
      if (!cancelled) {
        setBootReady(true);
      }
    };
    void completeBoot();

    return () => {
      cancelled = true;
    };
  }, [statusSettled]);

  useEffect(() => {
    const timer = window.setTimeout(() => setBootReady(true), 5_000);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    if (!bootReady) {
      return;
    }
    const timer = window.setTimeout(() => setBootMounted(false), 280);
    return () => window.clearTimeout(timer);
  }, [bootReady]);

  useEffect(() => {
    mainRef.current?.scrollTo({ top: 0 });
  }, [page]);

  const activeTaskCount = useMemo(() => {
    if (controller.derived.isRunning || busy !== null) {
      return 1;
    }
    return 0;
  }, [busy, controller.derived.isRunning]);

  const handleNavigate = (next: PageId) => {
    setPage(next);
  };

  return (
    <div
      className={`app-shell${bootReady ? "" : " app-booting"}`}
      aria-busy={!bootReady || busy !== null}
    >
      <aside
        className="app-sidebar"
        onMouseDown={(event) => handleTitlebarDrag(tauriRuntime, event)}
      >
        <SidebarAccountCard
          controller={controller}
          active={page === "account"}
          onOpen={() => handleNavigate("account")}
        />
        <Sidebar
          activePage={page}
          onNavigate={handleNavigate}
          activityCount={activeTaskCount}
          updateAvailable={Boolean(controller.updateInfo)}
          instancesCount={controller.instanceList?.instances.length ?? 0}
        />
        <div className="sidebar-meta">
          <span>Mossbridge {controller.status?.launcherVersion ?? "0.1.0"}</span>
          <span>非官方私人服务器客户端</span>
        </div>
      </aside>

      <div className="app-body">
        <div
          className="window-drag-bar"
          data-tauri-drag-region
          aria-hidden="true"
        />
        <main className="app-main" ref={mainRef} aria-busy={busy !== null}>
          {controller.updateInfo && !controller.updateDismissed ? (
            <UpdateBanner
              update={controller.updateInfo}
              status={controller.updateStatus}
              message={controller.updateMessage}
              onInstall={() => void controller.installUpdate()}
              onDismiss={controller.dismissUpdate}
            />
          ) : null}

          <div className="page-transition" key={page}>
            {page === "overview" ? (
              <OverviewPage controller={controller} onNavigate={handleNavigate} />
            ) : null}
            {page === "account" ? (
              <AccountPage controller={controller} />
            ) : null}
            {page === "instances" ? (
              <InstancesPage controller={controller} onNavigate={handleNavigate} />
            ) : null}
            {page === "packs" ? <PacksPage controller={controller} /> : null}
            {page === "activity" ? <ActivityPage controller={controller} /> : null}
            {page === "settings" ? <SettingsPage controller={controller} /> : null}
          </div>

          <footer className="app-footer">
            <span>Minecraft 是 Mojang Studios 的商标，本项目与其无隶属关系。</span>
          </footer>
        </main>
      </div>

      <div
        className="window-chrome"
        onMouseDown={(event) => handleTitlebarDrag(tauriRuntime, event)}
      >
        <span className="window-chrome-drag" aria-hidden="true" />
        <WindowControls enabled={tauriRuntime} />
      </div>

      <DeviceCodeDialog
        prompt={controller.devicePrompt}
        onClose={controller.dismissDevicePrompt}
      />

      {bootMounted ? (
        <BootScreen
          messages={loadingMessages.current}
          settled={statusSettled}
          leaving={bootReady}
        />
      ) : null}
    </div>
  );
}
