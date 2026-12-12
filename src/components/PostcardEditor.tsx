import { useRef, useState } from "react";
import type { GameInstance } from "../api";
import { defaultCard, savePostcard, scenes, useCardImage, usePostcard, type Postcard } from "../lib/postcards";
import { Field, Modal, Notice } from "./Primitives";

export function InstanceThumbnail({ id }: { id: string }) {
  const { src, isLineArt } = useCardImage(usePostcard(id));
  return <img className={`instance-thumbnail${isLineArt ? " is-line" : ""}`} src={src} alt="" loading="lazy" />;
}

export function PostcardEditor({ instance, onClose }: { instance: GameInstance; onClose: () => void }) {
  const saved = usePostcard(instance.id);
  const [draft, setDraft] = useState<Postcard>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const card = draft ?? saved;
  const { src, isLineArt } = useCardImage(card);

  async function choosePhoto(file: File) {
    setError("");
    if (!["image/jpeg", "image/png", "image/webp"].includes(file.type) || file.size > 10 * 1024 * 1024) {
      setError("请选择 10 MB 以内的 JPG、PNG 或 WebP 图片。");
      return;
    }
    setBusy(true);
    try {
      const image = await createImageBitmap(file);
      image.close();
      setDraft({ ...card, photo: file, scene: isLineArt ? "pine" : card.scene,
        title: isLineArt ? instance.name.slice(0, 24) : card.title });
    } catch {
      setError("无法读取这张图片，请换一张。");
    } finally {
      setBusy(false);
    }
  }

  async function save() {
    setBusy(true);
    try {
      await savePostcard(instance.id, { ...card, title: card.title.trim(), note: card.note.trim() });
      onClose();
    } catch {
      setError("无法在本机保存封面，请检查可用空间后重试。");
      setBusy(false);
    }
  }

  return (
    <Modal open onClose={onClose} title="编辑封面" description={`${instance.name} · 仅保存在本机`} closeDisabled={busy}
      footer={<>
        <button type="button" className="button" disabled={busy} onClick={onClose}>取消</button>
        <button type="button" className="button button-primary" disabled={busy || !draft} onClick={() => void save()}>保存封面</button>
      </>}>
      <div className="cover-options">
        {scenes.map((scene, index) => (
          <button type="button" key={scene.id} disabled={busy} aria-pressed={!card.photo && scene.id === card.scene}
            onClick={() => { setDraft(defaultCard(index)); setError(""); }}>
            <img src={scene.image} alt="" />{scene.label}
          </button>
        ))}
      </div>
      <input type="file" hidden ref={picker} accept="image/png,image/jpeg,image/webp" onChange={(event) => {
        const file = event.currentTarget.files?.[0];
        event.currentTarget.value = "";
        if (file) void choosePhoto(file);
      }} />
      <button type="button" className="button" disabled={busy} onClick={() => picker.current?.click()}>
        {card.photo ? "更换本地图片" : "使用本地图片"}
      </button>
      {card.photo && src && <img src={src} className="custom-cover-preview" alt="本地封面预览" />}
      {!isLineArt && <>
        <Field label="封面标题">
          <input value={card.title} maxLength={24} disabled={busy} onChange={(event) => setDraft({ ...card, title: event.target.value })} />
        </Field>
        <Field label="寄语" hint="标题和寄语都留空时只显示图片。">
          <input value={card.note} maxLength={48} disabled={busy} onChange={(event) => setDraft({ ...card, note: event.target.value })} />
        </Field>
      </>}
      {error && <Notice tone="danger">{error}</Notice>}
    </Modal>
  );
}
