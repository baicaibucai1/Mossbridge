import { useEffect, useState } from "react";
import type { DeviceCodePrompt } from "../api";
import { CopyIcon } from "./Icons";
import { Modal, ProgressBar, StatusBadge } from "./Primitives";

function formatRemaining(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(safe / 60);
  const rest = safe % 60;
  return `${minutes}:${rest.toString().padStart(2, "0")}`;
}

export function DeviceCodeDialog({
  prompt,
  onClose,
}: {
  prompt: DeviceCodePrompt | null;
  onClose: () => void;
}) {
  const [remaining, setRemaining] = useState(prompt?.expiresIn ?? 0);
  const [copied, setCopied] = useState(false);
  const url = prompt?.verificationUriComplete ?? prompt?.verificationUri ?? "";

  useEffect(() => {
    if (!prompt) {
      return;
    }
    setRemaining(prompt.expiresIn);
    const startedAt = Date.now();
    const timer = window.setInterval(() => {
      const elapsed = (Date.now() - startedAt) / 1000;
      setRemaining(Math.max(0, prompt.expiresIn - elapsed));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [prompt]);

  if (!prompt) {
    return null;
  }

  const expired = remaining <= 0;

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(prompt.userCode);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setCopied(false);
    }
  };

  return (
    <Modal
      open
      onClose={onClose}
      title="在浏览器中完成登录"
      description="授权完成后，账户状态会自动更新；此窗口不会显示任何令牌。"
      size="small"
      closeLabel="关闭登录提示"
      footer={
        <button className="button button-secondary" type="button" onClick={onClose}>
          取消并关闭窗口
        </button>
      }
    >
      <ol className="device-steps">
        <li>
          <span className="device-step-index">1</span>
          <div>
            <strong>打开微软登录页</strong>
            <a href={url} target="_blank" rel="noreferrer">
              {url}
            </a>
          </div>
        </li>
        <li>
          <span className="device-step-index">2</span>
          <div>
            <strong>输入下方一次性代码</strong>
            <div className="device-code-row">
              <code className="device-code-value" aria-live="polite">
                {prompt.userCode}
              </code>
              <button
                className="button button-secondary"
                type="button"
                onClick={() => void handleCopy()}
              >
                <CopyIcon />
                {copied ? "已复制" : "复制"}
              </button>
            </div>
          </div>
        </li>
        <li>
          <span className="device-step-index">3</span>
          <div>
            <strong>等待授权完成</strong>
            <span className="device-step-note">{prompt.message}</span>
          </div>
        </li>
      </ol>

      <div className="device-status">
        <StatusBadge
          tone={expired ? "danger" : "info"}
          label={expired ? "代码已过期" : "等待授权"}
          pulse={!expired}
        />
        <span className="device-remaining" aria-live="polite">
          剩余 {formatRemaining(remaining)}
        </span>
      </div>
      <ProgressBar
        value={expired ? 100 : (remaining / prompt.expiresIn) * 100}
        label="设备码剩余时间"
      />
      <p className="muted-note">
        关闭此窗口不会取消后台登录流程；重新登录可再次获取新的设备码。
      </p>
    </Modal>
  );
}
