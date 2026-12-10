import { useEffect, useState } from "react";
import brandIcon from "../../docs/icon-concepts/mossbridge-icon-white.svg";

export function BootScreen({
  messages,
  settled,
  leaving,
}: {
  messages: string[];
  settled: boolean;
  leaving: boolean;
}) {
  const [messageIndex, setMessageIndex] = useState(0);

  useEffect(() => {
    if (settled || messages.length < 2) {
      return;
    }
    const timer = window.setInterval(() => {
      setMessageIndex((current) => (current + 1) % messages.length);
    }, 1_350);
    return () => window.clearInterval(timer);
  }, [messages, settled]);

  const message = settled
    ? "正在完成启动准备"
    : (messages[messageIndex % messages.length] ?? "正在准备 Mossbridge");

  return (
    <section
      className={`boot-screen${leaving ? " is-leaving" : ""}`}
      role="status"
      aria-live="polite"
      aria-label="Mossbridge 正在启动"
    >
      <div className="boot-emblem" aria-hidden="true">
        <span className="boot-orbit" />
        <span className="boot-logo">
          <img src={brandIcon} alt="" />
        </span>
      </div>
      <span className="boot-kicker">MOSSBRIDGE</span>
      <p className="boot-message" key={message}>
        {message}
      </p>
      <div className="boot-progress" aria-hidden="true">
        <span />
      </div>
    </section>
  );
}
