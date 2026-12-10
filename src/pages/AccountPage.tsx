import type { LauncherController } from "../hooks/useLauncherState";
import { Field, Notice, PageHeader, SectionCard, StatusBadge } from "../components/Primitives";
import { KeyIcon, Spinner, UserIcon } from "../components/Icons";
import { ServerAccountPanel } from "../components/ServerAccountPanel";

export function AccountPage({ controller }: { controller: LauncherController }) {
  const {
    tauriRuntime,
    settings,
    updateSettings,
    accountStatus,
    accountBusy,
    accountError,
    handleMicrosoftSignIn,
    handleMicrosoftSignOut,
    busy,
    derived,
  } = controller;
  const profile = accountStatus.profile;

  return (
    <div className="page page-account">
      <PageHeader
        kicker="ACCOUNT"
        title="账户"
        description="服务器身份、皮肤与微软登录集中管理。"
      />

      <SectionCard
        title="服务器账户"
        description="由服务器 CLI 发放身份、换绑码与皮肤绑定。"
        icon={<UserIcon />}
      >
        <ServerAccountPanel controller={controller} />
      </SectionCard>

      <SectionCard
        title="微软账户"
        description="正版登录与 Mojang 皮肤"
        icon={<KeyIcon />}
        actions={
          <StatusBadge
            tone={profile ? "success" : "neutral"}
            label={profile ? "微软账户已登录" : "离线模式"}
          />
        }
      >
        <div className="settings-section">
          <Field
            label="游戏用户名"
            hint={
              profile
                ? "已登录微软账户，启动时优先使用正版身份；本地昵称仅作为退出账号后的备用。"
                : "用于多人服务器识别的本地昵称，修改后下次启动生效。"
            }
          >
            <input
              type="text"
              value={settings.username}
              maxLength={16}
              autoComplete="off"
              spellCheck={false}
              onChange={(event) =>
                updateSettings({ username: event.target.value })
              }
            />
          </Field>

          <Field
            label="Azure 应用 ID"
            hint="用于微软设备码登录的公开应用 ID，不是密钥。留空时使用构建内置值。"
          >
            <input
              type="text"
              value={settings.oauthClientId}
              maxLength={128}
              autoComplete="off"
              spellCheck={false}
              placeholder="构建已配置时可留空"
              onChange={(event) =>
                updateSettings({ oauthClientId: event.target.value.trim() })
              }
            />
          </Field>

          <div className="section-actions">
            {profile ? (
              <button
                className="button button-secondary"
                type="button"
                disabled={!tauriRuntime || accountBusy || busy !== null}
                onClick={() => void handleMicrosoftSignOut()}
              >
                {accountBusy ? <Spinner /> : null}
                {accountBusy ? "正在退出" : "退出账号"}
              </button>
            ) : (
              <button
                className="button button-secondary"
                type="button"
                disabled={
                  !tauriRuntime ||
                  !derived.microsoftConfigured ||
                  accountBusy ||
                  busy !== null
                }
                onClick={() => void handleMicrosoftSignIn()}
              >
                {accountBusy ? <Spinner /> : null}
                {accountBusy ? "等待浏览器授权" : "使用微软账户登录"}
              </button>
            )}
          </div>

          {accountError ? (
            <Notice tone="danger" title="账户操作失败">
              {accountError}
            </Notice>
          ) : null}
          {!profile && !derived.microsoftConfigured ? (
            <Notice tone="warning" title="尚未配置 Azure 应用 ID">
              填写上方 Azure 应用 ID，或在构建时配置内置值后才能发起微软登录。
            </Notice>
          ) : null}
        </div>
      </SectionCard>
    </div>
  );
}
