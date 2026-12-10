import type { LauncherController } from "../hooks/useLauncherState";
import { ChevronRightIcon } from "./Icons";
import { ServerAccountAvatar } from "./ServerAccountPanel";

export function SidebarAccountCard({
  controller,
  active,
  onOpen,
}: {
  controller: LauncherController;
  active: boolean;
  onOpen: () => void;
}) {
  const { accountStatus, serverAccount, settings } = controller;

  const profile = accountStatus.profile;
  const displayName =
    serverAccount?.account.playerName ?? profile?.name ?? settings.username;
  const accountKind = serverAccount
    ? serverAccount.mode === "managed"
      ? "服务器托管账户"
      : serverAccount.mode === "mixed"
        ? "混合账户"
        : "服务器离线账户"
    : profile
      ? "微软账户"
      : "离线账户";

  return (
    <button
      className={`sidebar-account${active ? " is-active" : ""}`}
      type="button"
      title="账户"
      aria-current={active ? "page" : undefined}
      onClick={onOpen}
    >
      {serverAccount ? (
        <ServerAccountAvatar account={serverAccount} />
      ) : (
        <span className="sidebar-account-avatar" aria-hidden="true">
          {(displayName.trim().slice(0, 1) || "M").toUpperCase()}
        </span>
      )}
      <span className="sidebar-account-copy">
        <span>账户</span>
        <strong>{displayName || "未命名玩家"}</strong>
        <small>{accountKind}</small>
      </span>
      <ChevronRightIcon />
    </button>
  );
}
