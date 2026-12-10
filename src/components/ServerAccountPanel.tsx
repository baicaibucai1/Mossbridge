import { useEffect, useMemo, useState } from "react";
import {
  chooseSkinFile,
  connectServerAccount,
  deleteServerAccount,
  deleteServerAccountSkin,
  enrollServerAccount,
  getServerAccountSkin,
  rebindServerAccount,
  refreshServerAccount,
  renameServerAccount,
  setActiveServerAccount,
  uploadServerAccountSkin,
  type AccountMode,
  type AccountServerConfig,
  type ServerAccountView,
  type SkinModel,
} from "../api";
import type { LauncherController } from "../hooks/useLauncherState";
import { errorMessage } from "../lib/format";
import { Field, Notice, StatusBadge } from "./Primitives";
import { KeyIcon, RefreshIcon, Spinner, UploadIcon, UserIcon } from "./Icons";

const MODE_LABELS: Record<AccountMode, string> = {
  offline: "纯离线",
  managed: "托管账户",
  mixed: "混合模式",
};

type EnrollMode = "create" | "rebind";

export function ServerAccountPanel({
  controller,
}: {
  controller: LauncherController;
}) {
  const {
    tauriRuntime,
    serverAccounts,
    serverAccount,
    refreshServerAccounts,
    activeInstance,
    busy,
    instanceBusy,
    phase,
    updateSettings,
  } = controller;
  const locked = !tauriRuntime || busy !== null || instanceBusy || phase !== "idle";

  const [cliUrl, setCliUrl] = useState(serverAccount?.cliUrl ?? "");
  const [accessKey, setAccessKey] = useState("");
  const [config, setConfig] = useState<AccountServerConfig | null>(null);
  const [accessKeyConfigured, setAccessKeyConfigured] = useState(false);
  const [selectedCliUrl, setSelectedCliUrl] = useState<string | null>(
    serverAccount?.cliUrl ?? null,
  );
  const [enrollMode, setEnrollMode] = useState<EnrollMode>("create");
  const [playerName, setPlayerName] = useState(activeInstance?.name ?? "");
  const [recoveryCode, setRecoveryCode] = useState("");
  const [skinModel, setSkinModel] = useState<SkinModel>("classic");
  const [issuedRecoveryCode, setIssuedRecoveryCode] = useState<string | null>(
    null,
  );
  const [accountBusy, setAccountBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const selected = useMemo(
    () =>
      serverAccounts.accounts.find(
        (account) => account.cliUrl === selectedCliUrl,
      ) ??
      serverAccount ??
      serverAccounts.accounts[0] ??
      null,
    [selectedCliUrl, serverAccount, serverAccounts.accounts],
  );

  useEffect(() => {
    if (selected && selected.cliUrl !== selectedCliUrl) {
      setSelectedCliUrl(selected.cliUrl);
    }
  }, [selected, selectedCliUrl]);

  useEffect(() => {
    if (selected) {
      setCliUrl(selected.cliUrl);
      setPlayerName(selected.account.playerName);
      setSkinModel(selected.account.skin?.model ?? "classic");
    }
  }, [selected]);

  const run = async <T,>(
    action: () => Promise<T>,
    success?: string,
  ): Promise<T | null> => {
    if (accountBusy) {
      return null;
    }
    setAccountBusy(true);
    setError(null);
    setMessage(null);
    try {
      const result = await action();
      if (success) {
        setMessage(success);
      }
      await refreshServerAccounts();
      return result;
    } catch (reason) {
      setError(errorMessage(reason));
      return null;
    } finally {
      setAccountBusy(false);
    }
  };

  const handleConnect = async () => {
    if (locked || accountBusy || !cliUrl.trim()) {
      return;
    }
    const result = await run(() =>
      connectServerAccount(cliUrl.trim(), accessKey),
    );
    if (!result) {
      return;
    }
    setConfig(result.config);
    setAccessKeyConfigured(result.accessKeyConfigured);
    setAccessKey("");
    setIssuedRecoveryCode(null);
    if (result.existingAccount) {
      setSelectedCliUrl(result.existingAccount.cliUrl);
      setPlayerName(result.existingAccount.account.playerName);
      setMessage("已连接服务器 CLI，并读取到本地保存的账户");
    } else {
      setMessage("已连接服务器 CLI，可以创建账户或使用换绑码");
    }
  };

  const handleEnroll = async () => {
    if (locked || accountBusy || !cliUrl.trim() || !playerName.trim()) {
      return;
    }
    const result = await run(() =>
      enrollServerAccount(cliUrl.trim(), playerName.trim()),
    );
    if (result) {
      setIssuedRecoveryCode(result.recoveryCode);
      setSelectedCliUrl(result.account.cliUrl);
      setPlayerName(result.account.account.playerName);
      updateSettings({ username: result.account.account.playerName });
      setMessage("服务器账户已创建，请立即保存换绑码");
    }
  };

  const handleRebind = async () => {
    if (
      locked ||
      accountBusy ||
      !cliUrl.trim() ||
      !recoveryCode.trim()
    ) {
      return;
    }
    const result = await run(
      () => rebindServerAccount(cliUrl.trim(), recoveryCode.trim()),
      "换绑成功，新的设备令牌已保存到 Windows 凭据管理器",
    );
    if (result) {
      setRecoveryCode("");
      setIssuedRecoveryCode(null);
      setSelectedCliUrl(result.cliUrl);
      updateSettings({ username: result.account.playerName });
    }
  };

  const handleRefresh = async () => {
    if (!selected || locked || accountBusy) {
      return;
    }
    await run(
      () => refreshServerAccount(selected.cliUrl),
      "账户资料已刷新",
    );
  };

  const handleRename = async () => {
    if (
      !selected ||
      locked ||
      accountBusy ||
      !playerName.trim() ||
      playerName.trim() === selected.account.playerName
    ) {
      return;
    }
    const result = await run(
      () => renameServerAccount(selected.cliUrl, playerName.trim()),
      "游戏名已更新，账户 ID 和皮肤绑定保持不变",
    );
    if (result) {
      updateSettings({ username: result.account.playerName });
    }
  };

  const handleSkin = async () => {
    if (!selected || locked || accountBusy) {
      return;
    }
    const path = await chooseSkinFile();
    if (!path) {
      return;
    }
    await run(
      () => uploadServerAccountSkin(selected.cliUrl, path, skinModel),
      "皮肤已保存，可在启动器账户中心预览；游戏内同步需要后续皮肤组件",
    );
  };

  const handleDeleteSkin = async () => {
    if (!selected?.account.skin || locked || accountBusy) {
      return;
    }
    await run(
      () => deleteServerAccountSkin(selected.cliUrl),
      "服务器账户已恢复默认皮肤",
    );
  };

  const handleActivate = async (account: ServerAccountView) => {
    if (account.active || locked || accountBusy) {
      return;
    }
    const result = await run(
      () => setActiveServerAccount(account.cliUrl).then(() => account),
    );
    if (result) {
      setSelectedCliUrl(result.cliUrl);
    }
  };

  const handleDelete = async () => {
    if (!selected || locked || accountBusy) {
      return;
    }
    const result = await run(
      () => deleteServerAccount(selected.cliUrl).then(() => true),
      "本机已移除该服务器账户；服务器上的账户仍保留",
    );
    if (result) {
      setSelectedCliUrl(null);
    }
  };

  return (
    <div className="server-account-panel">
      <div className="settings-status-row">
        <StatusBadge
          tone={serverAccounts.accounts.length > 0 ? "success" : "neutral"}
          label={
            serverAccounts.accounts.length > 0
              ? `${serverAccounts.accounts.length} 个服务器账户`
              : "未绑定服务器账户"
          }
        />
        <span className="muted-note">
          账户决定服务器内名字和稳定 UUID，并保存皮肤资料。
        </span>
      </div>

      {serverAccounts.accounts.length > 0 ? (
        <div className="server-account-list" role="list">
          {serverAccounts.accounts.map((account) => (
            <button
              className={`server-account-chip${
                selected?.cliUrl === account.cliUrl ? " is-selected" : ""
              }${account.active ? " is-active" : ""}`}
              key={account.cliUrl}
              type="button"
              disabled={locked || accountBusy}
              onClick={() => {
                setSelectedCliUrl(account.cliUrl);
                setPlayerName(account.account.playerName);
                setSkinModel(account.account.skin?.model ?? "classic");
                if (!account.active) {
                  void handleActivate(account);
                }
              }}
            >
              <ServerAccountAvatar account={account} />
              <span>
                <strong>{account.account.playerName}</strong>
                <small>{MODE_LABELS[account.mode]}</small>
              </span>
              {account.active ? (
                <StatusBadge tone="success" label="当前" />
              ) : null}
            </button>
          ))}
        </div>
      ) : null}

      {selected ? (
        <div className="server-account-profile">
          <SkinPreview
            cliUrl={selected.cliUrl}
            account={selected}
          />
          <div className="server-account-profile-copy">
            <span className="server-account-kicker">
              {MODE_LABELS[selected.mode]} · {selected.deviceName}
            </span>
            <strong>{selected.account.playerName}</strong>
            <small title={selected.account.playerUuid}>
              稳定 UUID {selected.account.playerUuid.slice(0, 8)}…
            </small>
            <small title={selected.cliUrl}>{selected.cliUrl}</small>
          </div>
          <div className="server-account-profile-actions">
            <button
              className="button button-secondary button-small"
              type="button"
              disabled={locked || accountBusy}
              onClick={() => void handleRefresh()}
            >
              <RefreshIcon />
              刷新
            </button>
            <button
              className="button button-secondary button-small"
              type="button"
              disabled={locked || accountBusy}
              onClick={() => void handleActivate(selected)}
            >
              <UserIcon />
              {selected.active ? "当前账户" : "设为当前"}
            </button>
          </div>
        </div>
      ) : null}

      <div className="server-account-form">
        <Field
          label="服务器 CLI 地址"
          hint="账户与皮肤服务由该 CLI 提供；公网使用 HTTPS"
        >
          <input
            type="text"
            value={cliUrl}
            maxLength={512}
            placeholder="https://mc.example.com:35384"
            autoComplete="off"
            spellCheck={false}
            disabled={locked || accountBusy}
            onChange={(event) => setCliUrl(event.target.value)}
          />
        </Field>
        <Field
          label="CLI 访问密钥"
          hint={
            accessKeyConfigured
              ? "已保存。留空不会覆盖现有密钥。"
              : "服务器关闭访问控制时可留空"
          }
        >
          <input
            type="password"
            value={accessKey}
            maxLength={512}
            placeholder={accessKeyConfigured ? "已保存，输入新值可替换" : "可留空"}
            autoComplete="off"
            disabled={locked || accountBusy}
            onChange={(event) => setAccessKey(event.target.value)}
          />
        </Field>
        <button
          className="button button-secondary"
          type="button"
          disabled={locked || accountBusy || !cliUrl.trim()}
          onClick={() => void handleConnect()}
        >
          {accountBusy ? <Spinner /> : <KeyIcon />}
          连接服务器 CLI
        </button>
      </div>

      {config || selected ? (
        (() => {
          const mode = config?.mode ?? selected?.mode ?? "offline";
          return (
            <div className="server-account-mode">
              <StatusBadge
                tone={mode === "managed" ? "info" : "success"}
                label={MODE_LABELS[mode]}
              />
              <span>
                {mode === "offline"
                  ? "服务器接受未托管玩家；此模式不能保证改名后数据不变。"
                  : mode === "managed"
                    ? "服务器只接受已绑定设备令牌的托管账户。"
                    : "托管账户使用稳定 UUID；游客仍可按游戏名加入。"}
              </span>
            </div>
          );
        })()
      ) : null}

      <div className="server-account-tabs" role="tablist" aria-label="账户操作">
        <button
          type="button"
          role="tab"
          aria-selected={enrollMode === "create"}
          className={enrollMode === "create" ? "is-active" : ""}
          onClick={() => setEnrollMode("create")}
        >
          创建托管账户
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={enrollMode === "rebind"}
          className={enrollMode === "rebind" ? "is-active" : ""}
          onClick={() => setEnrollMode("rebind")}
        >
          使用换绑码
        </button>
      </div>

      {issuedRecoveryCode ? (
        <div className="server-account-recovery" role="status">
          <span>只显示一次的换绑码</span>
          <strong>{issuedRecoveryCode}</strong>
          <button
            className="text-button"
            type="button"
            onClick={() => {
              const clipboard = navigator.clipboard;
              if (!clipboard) {
                setError("无法访问剪贴板，请手动抄写换绑码");
                return;
              }
              void clipboard
                .writeText(issuedRecoveryCode)
                .then(() => setMessage("换绑码已复制"))
                .catch(() => setError("无法访问剪贴板，请手动抄写换绑码"));
            }}
          >
            复制
          </button>
          <small>
            更换设备或在其他电脑登录时使用。服务器只保存哈希，遗失后需管理员重置。
          </small>
        </div>
      ) : null}

      {enrollMode === "create" ? (
        <div className="server-account-enroll">
          <Field
            label="游戏名"
            hint="3–16 位字母、数字或下划线；托管模式下跨改名保持 UUID"
          >
            <input
              type="text"
              value={playerName}
              maxLength={16}
              autoComplete="off"
              spellCheck={false}
              disabled={locked || accountBusy}
              onChange={(event) => setPlayerName(event.target.value)}
            />
          </Field>
          <button
            className="button button-primary"
            type="button"
            disabled={
              locked ||
              accountBusy ||
              !cliUrl.trim() ||
              !playerName.trim()
            }
            onClick={() => void handleEnroll()}
          >
            {accountBusy ? <Spinner /> : <UserIcon />}
            创建服务器账户
          </button>
        </div>
      ) : (
        <div className="server-account-enroll">
          <Field
            label="6 位换绑码"
            hint="新设备输入后换取新的设备令牌，旧设备令牌会失效"
          >
            <input
              type="text"
              value={recoveryCode}
              maxLength={12}
              autoComplete="one-time-code"
              spellCheck={false}
              placeholder="例如 7K3M9Q"
              disabled={locked || accountBusy}
              onChange={(event) => setRecoveryCode(event.target.value)}
            />
          </Field>
          <button
            className="button button-primary"
            type="button"
            disabled={
              locked ||
              accountBusy ||
              !cliUrl.trim() ||
              recoveryCode.trim().length < 6
            }
            onClick={() => void handleRebind()}
          >
            {accountBusy ? <Spinner /> : <KeyIcon />}
            换绑到此设备
          </button>
        </div>
      )}

      {selected ? (
        <div className="server-account-management">
          <div className="server-account-management-head">
            <strong>账户维护</strong>
            <span>改名不会改变账户 ID；皮肤绑定账户。</span>
          </div>
          <div className="server-account-inline">
            <input
              type="text"
              value={playerName}
              maxLength={16}
              aria-label="新的游戏名"
              disabled={locked || accountBusy}
              onChange={(event) => setPlayerName(event.target.value)}
            />
            <button
              className="button button-secondary"
              type="button"
              disabled={
                locked ||
                accountBusy ||
                !playerName.trim() ||
                playerName.trim() === selected.account.playerName
              }
              onClick={() => void handleRename()}
            >
              更新游戏名
            </button>
          </div>
          <div className="server-account-inline">
            <select
              value={skinModel}
              aria-label="皮肤模型"
              disabled={locked || accountBusy}
              onChange={(event) =>
                setSkinModel(event.target.value === "slim" ? "slim" : "classic")
              }
            >
              <option value="classic">Classic</option>
              <option value="slim">Slim</option>
            </select>
            <button
              className="button button-secondary"
              type="button"
              disabled={locked || accountBusy}
              onClick={() => void handleSkin()}
            >
              {accountBusy ? <Spinner /> : <UploadIcon />}
              上传 PNG 皮肤
            </button>
            {selected.account.skin ? (
              <button
                className="text-button"
                type="button"
                disabled={locked || accountBusy}
                onClick={() => void handleDeleteSkin()}
              >
                恢复默认皮肤
              </button>
            ) : null}
          </div>
          <div className="server-account-danger">
            <button
              className="text-button text-button-danger"
              type="button"
              disabled={locked || accountBusy}
              onClick={() => void handleDelete()}
            >
              从本机移除账户
            </button>
            <span>只删除本机令牌和资料，不删除服务器账户。</span>
          </div>
        </div>
      ) : null}

      {message ? (
        <Notice tone="success" title="账户操作完成">
          {message}
        </Notice>
      ) : null}
      {error ? (
        <Notice tone="danger" title="账户操作失败">
          {error}
        </Notice>
      ) : null}
    </div>
  );
}

export function ServerAccountAvatar({
  account,
}: {
  account: ServerAccountView;
}) {
  const src = useSkinObjectUrl(account.cliUrl, account.account.skin);
  return (
    <span className="server-account-head" aria-hidden="true">
      {src ? <img src={src} alt="" /> : <span>?</span>}
    </span>
  );
}

function SkinPreview({
  cliUrl,
  account,
}: {
  cliUrl: string;
  account: ServerAccountView;
}) {
  const src = useSkinObjectUrl(cliUrl, account.account.skin);
  return (
    <div className="server-account-skin" aria-label="Minecraft 皮肤预览">
      {src ? <img src={src} alt="" /> : <UserIcon />}
    </div>
  );
}

function useSkinObjectUrl(
  cliUrl: string,
  skin: ServerAccountView["account"]["skin"],
): string | null {
  const [url, setUrl] = useState<string | null>(null);

  useEffect(() => {
    let disposed = false;
    let objectUrl: string | null = null;
    setUrl(null);
    if (!skin) {
      return () => undefined;
    }
    void getServerAccountSkin(cliUrl)
      .then((bytes) => {
        if (disposed) {
          return;
        }
        const buffer = new ArrayBuffer(bytes.byteLength);
        new Uint8Array(buffer).set(bytes);
        objectUrl = URL.createObjectURL(
          new Blob([buffer], { type: "image/png" }),
        );
        setUrl(objectUrl);
      })
      .catch(() => {
        if (!disposed) {
          setUrl(null);
        }
      });
    return () => {
      disposed = true;
      if (objectUrl) {
        URL.revokeObjectURL(objectUrl);
      }
    };
  }, [cliUrl, skin?.hash]);

  return url;
}
