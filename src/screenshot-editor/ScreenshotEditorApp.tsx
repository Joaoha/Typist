import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { listen } from "@tauri-apps/api/event";
import {
  Eraser,
  Highlighter,
  Loader2,
  MousePointer2,
  MoveUpRight,
  Pencil,
  Redo2,
  Square,
  Trash2,
  Type,
  Undo2,
} from "lucide-react";
import { commands, type MeetingAsset } from "@/bindings";
import i18n, { syncLanguageFromSettings } from "@/i18n";
import { getLanguageDirection } from "@/lib/utils/rtl";
import { formatOffsetMs } from "@/utils/meetingFormat";
import {
  DEFAULT_INK,
  HIGHLIGHTER_INK,
  INK_COLOURS,
  drawShapes,
  hitTest,
  isWorthKeeping,
  moveShape,
  newShapeId,
  parseAnnotations,
  renderFlattened,
  serializeAnnotations,
  shapeBounds,
  strokeUnit,
  textFont,
  toolSize,
  type DrawTool,
  type Shape,
  type TextShape,
  type Tool,
} from "@/utils/annotations";
import { Alert } from "@/components/ui/Alert";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";

/** Sent by the backend when the window should show a screenshot. */
const OPEN_EVENT = "screenshot-editor-open";
/** Sent by the backend when the window's close button was pressed. */
const CLOSE_EVENT = "screenshot-editor-close-requested";

/** Longest title the backend keeps. */
const MAX_TITLE_CHARS = 120;

interface Loaded {
  asset: MeetingAsset;
  image: HTMLImageElement;
  width: number;
  height: number;
  fresh: boolean;
  /** Base stroke width for this image, in image pixels. */
  unit: number;
}

interface History {
  stack: Shape[][];
  index: number;
}

interface TextDraft {
  /** Remounts the input for each new piece of text. */
  key: number;
  /** The text shape being edited, when it is not a new one. */
  editingId: string | null;
  x: number;
  y: number;
  color: string;
  size: number;
  value: string;
}

type Drag =
  | { kind: "draw" }
  | {
      kind: "move";
      startX: number;
      startY: number;
      original: Shape;
      moved: boolean;
    };

const TOOLS: { id: Tool; icon: React.ElementType; hotkey: string }[] = [
  { id: "select", icon: MousePointer2, hotkey: "v" },
  { id: "pen", icon: Pencil, hotkey: "p" },
  { id: "arrow", icon: MoveUpRight, hotkey: "a" },
  { id: "box", icon: Square, hotkey: "b" },
  { id: "highlighter", icon: Highlighter, hotkey: "h" },
  { id: "text", icon: Type, hotkey: "t" },
];

const EMPTY_HISTORY: History = { stack: [[]], index: 0 };

const errorText = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const isEditable = (target: EventTarget | null): boolean =>
  target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;

const draftAsShape = (draft: TextDraft): TextShape | null => {
  const text = draft.value.trim();
  if (!text) return null;
  return {
    id: draft.editingId ?? newShapeId(),
    type: "text",
    color: draft.color,
    size: draft.size,
    x: draft.x,
    y: draft.y,
    text,
  };
};

/** `shapes` with the text being typed put in (or taken out, when blank). */
const withTextDraft = (shapes: Shape[], draft: TextDraft | null): Shape[] => {
  if (!draft) return shapes;
  const shape = draftAsShape(draft);
  if (draft.editingId) {
    return shapes.flatMap((s) =>
      s.id === draft.editingId ? (shape ? [shape] : []) : [s],
    );
  }
  return shape ? [...shapes, shape] : shapes;
};

/**
 * The screenshot editor window: a title for the screenshot, and pen, arrow,
 * box, highlighter and text to draw on it. It opens straight after a capture
 * and again from the meeting timeline. The drawing is saved as data beside
 * the original image, so every annotation can still be moved, changed or
 * removed the next time.
 */
const ScreenshotEditorApp: React.FC = () => {
  const { t } = useTranslation();
  const [data, setData] = useState<Loaded | null>(null);
  const [loading, setLoading] = useState(true);
  const [title, setTitle] = useState("");
  const [history, setHistory] = useState<History>(EMPTY_HISTORY);
  /** The shapes while one is being dragged, before the move is committed. */
  const [live, setLive] = useState<Shape[] | null>(null);
  const [draft, setDraft] = useState<Shape | null>(null);
  const [textDraft, setTextDraft] = useState<TextDraft | null>(null);
  const [tool, setTool] = useState<Tool>("pen");
  const [colour, setColour] = useState<string>(DEFAULT_INK);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [scale, setScale] = useState(1);
  const [saving, setSaving] = useState(false);
  const [confirmingDiscard, setConfirmingDiscard] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const canvasRef = useRef<HTMLCanvasElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLInputElement>(null);
  const dragRef = useRef<Drag | null>(null);
  const loadSeq = useRef(0);
  const textKey = useRef(0);
  const busyRef = useRef(false);
  /** What is stored for the screenshot on show, to tell if anything changed. */
  const baseline = useRef<{ title: string; annotations: string | null }>({
    title: "",
    annotations: null,
  });

  const shapes = history.stack[history.index];
  const shown = live ?? shapes;
  const direction = getLanguageDirection(i18n.language);

  // The latest state, for handlers that outlive a render (backend events).
  const latest = useRef({ data, title, shapes, textDraft });
  latest.current = { data, title, shapes, textDraft };

  const pushShapes = useCallback((next: Shape[]) => {
    setHistory((h) => ({
      stack: [...h.stack.slice(0, h.index + 1), next],
      index: h.index + 1,
    }));
  }, []);

  const load = useCallback(async () => {
    const seq = ++loadSeq.current;
    setLoading(true);
    setError(null);
    setConfirmingDiscard(false);
    await syncLanguageFromSettings();
    try {
      const result = await commands.getScreenshotEditor();
      if (seq !== loadSeq.current) return;
      if (result.status !== "ok") throw new Error(result.error);
      const opened = result.data;
      if (!opened) {
        setData(null);
        return;
      }
      const image = new Image();
      image.src = `data:image/png;base64,${opened.original_base64}`;
      await image.decode();
      if (seq !== loadSeq.current) return;
      const stored = parseAnnotations(opened.annotations);
      baseline.current = {
        title: opened.asset.title ?? "",
        annotations: serializeAnnotations(stored),
      };
      setData({
        asset: opened.asset,
        image,
        width: opened.width,
        height: opened.height,
        fresh: opened.fresh,
        unit: strokeUnit(opened.width, opened.height),
      });
      setTitle(opened.asset.title ?? "");
      setHistory({ stack: [stored], index: 0 });
      setLive(null);
      setDraft(null);
      setTextDraft(null);
      setSelectedId(null);
      // Reopened with annotations: start on the tool that edits them.
      setTool(stored.length > 0 ? "select" : "pen");
      setColour(DEFAULT_INK);
    } catch (e) {
      if (seq !== loadSeq.current) return;
      setData(null);
      setError(t("screenshotEditor.loadError", { error: errorText(e) }));
    } finally {
      if (seq === loadSeq.current) setLoading(false);
    }
  }, [t]);

  /** Save the title and the drawing when either changed. */
  const save = useCallback(async (): Promise<boolean> => {
    const current = latest.current;
    if (!current.data) return true;
    const finalShapes = withTextDraft(current.shapes, current.textDraft);
    const nextTitle = current.title.trim();
    const annotations = serializeAnnotations(finalShapes);
    if (
      nextTitle === baseline.current.title.trim() &&
      annotations === baseline.current.annotations
    ) {
      return true;
    }
    setSaving(true);
    setError(null);
    try {
      const { asset, image, width, height } = current.data;
      const rendered = annotations
        ? renderFlattened(image, width, height, finalShapes)
        : null;
      const result = await commands.saveScreenshotEdit(
        asset.id,
        nextTitle || null,
        annotations,
        rendered,
      );
      if (result.status !== "ok") throw new Error(result.error);
      baseline.current = { title: nextTitle, annotations };
      return true;
    } catch (e) {
      setError(t("screenshotEditor.saveError", { error: errorText(e) }));
      return false;
    } finally {
      setSaving(false);
    }
  }, [t]);

  const close = useCallback(async () => {
    // Nothing of this screenshot may show when the window is next opened.
    loadSeq.current++;
    setData(null);
    setLoading(true);
    setError(null);
    try {
      await commands.closeScreenshotEditor();
    } catch (e) {
      console.error("Failed to close the screenshot editor:", e);
    }
  }, []);

  const saveAndClose = useCallback(async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    try {
      if (await save()) await close();
    } finally {
      busyRef.current = false;
    }
  }, [save, close]);

  const discard = useCallback(async () => {
    const current = latest.current.data;
    if (!current || busyRef.current) return;
    busyRef.current = true;
    try {
      const result = await commands.deleteMeetingAsset(current.asset.id);
      if (result.status !== "ok") throw new Error(result.error);
      await close();
    } catch (e) {
      setError(t("screenshotEditor.deleteError", { error: errorText(e) }));
    } finally {
      busyRef.current = false;
      setConfirmingDiscard(false);
    }
  }, [close, t]);

  useEffect(() => {
    load();
    // Opened on another screenshot while one is showing: keep that one's
    // changes first.
    const unlistenOpen = listen(OPEN_EVENT, async () => {
      await save();
      load();
    });
    const unlistenClose = listen(CLOSE_EVENT, () => {
      void saveAndClose();
    });
    return () => {
      unlistenOpen.then((fn) => fn());
      unlistenClose.then((fn) => fn());
    };
  }, [load, save, saveAndClose]);

  // Straight after a capture the first thing to do is name it.
  const assetId = data?.asset.id;
  const fresh = data?.fresh ?? false;
  useEffect(() => {
    if (assetId === undefined || !fresh) return;
    titleRef.current?.focus();
    titleRef.current?.select();
  }, [assetId, fresh]);

  // Fit the image in the space the window gives it.
  const imageWidth = data?.width ?? 0;
  const imageHeight = data?.height ?? 0;
  useEffect(() => {
    const stage = stageRef.current;
    if (!stage || !imageWidth || !imageHeight) return;
    const fit = () => {
      const availableWidth = stage.clientWidth - 32;
      const availableHeight = stage.clientHeight - 32;
      if (availableWidth <= 0 || availableHeight <= 0) return;
      const fitted = Math.min(
        availableWidth / imageWidth,
        availableHeight / imageHeight,
      );
      // A small snip may be shown larger, so it can be drawn on.
      const most = Math.max(imageWidth, imageHeight) < 400 ? 2 : 1;
      setScale(Math.min(fitted, most));
    };
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(stage);
    return () => observer.disconnect();
  }, [imageWidth, imageHeight]);

  // Paint the screenshot, the shapes, and the outline of the selected one.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !data) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, data.width, data.height);
    ctx.drawImage(data.image, 0, 0, data.width, data.height);
    const hidden = textDraft?.editingId;
    const visible = hidden ? shown.filter((s) => s.id !== hidden) : shown;
    drawShapes(ctx, draft ? [...visible, draft] : visible);
    const selected = visible.find((s) => s.id === selectedId);
    if (selected) {
      const measure = (text: string, font: string) => {
        ctx.font = font;
        return ctx.measureText(text).width;
      };
      const b = shapeBounds(selected, measure);
      const pad = data.unit * 2;
      const line = Math.max(1, data.unit / 2);
      ctx.save();
      ctx.lineWidth = line;
      ctx.setLineDash([line * 4, line * 3]);
      for (const [stroke, offset] of [
        ["#ffffff", 0],
        ["#111111", line * 3.5],
      ] as const) {
        ctx.strokeStyle = stroke;
        ctx.lineDashOffset = offset;
        ctx.strokeRect(
          b.x - pad,
          b.y - pad,
          b.width + pad * 2,
          b.height + pad * 2,
        );
      }
      ctx.restore();
    }
  }, [data, shown, draft, selectedId, textDraft?.editingId]);

  const commitText = useCallback(
    (key?: number) => {
      const current = latest.current.textDraft;
      if (!current || (key !== undefined && current.key !== key)) return;
      const next = withTextDraft(latest.current.shapes, current);
      if (next !== latest.current.shapes) pushShapes(next);
      latest.current.textDraft = null;
      setTextDraft(null);
    },
    [pushShapes],
  );

  const chooseTool = useCallback(
    (next: Tool) => {
      commitText();
      setTool(next);
      if (next !== "select") setSelectedId(null);
      // A highlighter starts out yellow; the other tools in the default ink.
      setColour((c) =>
        next === "highlighter" && c === DEFAULT_INK
          ? HIGHLIGHTER_INK
          : next !== "highlighter" && c === HIGHLIGHTER_INK
            ? DEFAULT_INK
            : c,
      );
    },
    [commitText],
  );

  const chooseColour = (next: string) => {
    setColour(next);
    if (textDraft) {
      setTextDraft({ ...textDraft, color: next });
      return;
    }
    const selected = shapes.find((s) => s.id === selectedId);
    if (selected && selected.color !== next) {
      pushShapes(
        shapes.map((s) => (s.id === selected.id ? { ...s, color: next } : s)),
      );
    }
  };

  const undo = useCallback(() => {
    setSelectedId(null);
    setHistory((h) => (h.index > 0 ? { ...h, index: h.index - 1 } : h));
  }, []);

  const redo = useCallback(() => {
    setSelectedId(null);
    setHistory((h) =>
      h.index < h.stack.length - 1 ? { ...h, index: h.index + 1 } : h,
    );
  }, []);

  const deleteSelected = useCallback(() => {
    const current = latest.current.shapes;
    if (!selectedId || !current.some((s) => s.id === selectedId)) return;
    pushShapes(current.filter((s) => s.id !== selectedId));
    setSelectedId(null);
  }, [pushShapes, selectedId]);

  const clearAll = () => {
    if (shapes.length === 0) return;
    pushShapes([]);
    setSelectedId(null);
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!latest.current.data) {
        if (e.key === "Escape") void close();
        return;
      }
      const mod = e.ctrlKey || e.metaKey;
      const key = e.key.toLowerCase();
      if (mod && (key === "s" || key === "enter")) {
        e.preventDefault();
        void saveAndClose();
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        if (selectedId) setSelectedId(null);
        else void saveAndClose();
        return;
      }
      // Everything below would get in the way of typing.
      if (isEditable(e.target)) return;
      if (mod && key === "z") {
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
      } else if (mod && key === "y") {
        e.preventDefault();
        redo();
      } else if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        deleteSelected();
      } else if (!mod && !e.altKey) {
        const match = TOOLS.find((item) => item.hotkey === key);
        if (match) {
          e.preventDefault();
          chooseTool(match.id);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [chooseTool, close, deleteSelected, redo, saveAndClose, selectedId, undo]);

  const toImage = (e: React.PointerEvent | React.MouseEvent) => {
    const canvas = canvasRef.current;
    if (!canvas || !data) return { x: 0, y: 0 };
    const rect = canvas.getBoundingClientRect();
    return {
      x: ((e.clientX - rect.left) * data.width) / rect.width,
      y: ((e.clientY - rect.top) * data.height) / rect.height,
    };
  };

  const startDrawing = (kind: DrawTool, x: number, y: number): Shape => {
    const base = {
      id: newShapeId(),
      color: colour,
      size: toolSize(kind, data?.unit ?? 2),
    };
    switch (kind) {
      case "pen":
      case "highlighter":
        return { ...base, type: kind, points: [[x, y]] };
      case "arrow":
        return { ...base, type: "arrow", x1: x, y1: y, x2: x, y2: y };
      case "box":
        return { ...base, type: "box", x, y, width: 0, height: 0 };
      case "text":
        return { ...base, type: "text", x, y, text: "" };
    }
  };

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!data || e.button !== 0 || saving) return;
    const { x, y } = toImage(e);
    if (tool === "text") {
      commitText();
      const next: TextDraft = {
        key: ++textKey.current,
        editingId: null,
        x,
        y,
        color: colour,
        size: toolSize("text", data.unit),
        value: "",
      };
      latest.current.textDraft = next;
      setTextDraft(next);
      return;
    }
    commitText();
    if (tool === "select") {
      const hit = hitTest(latest.current.shapes, x, y, data.unit * 3);
      setSelectedId(hit?.id ?? null);
      if (!hit) return;
      dragRef.current = {
        kind: "move",
        startX: x,
        startY: y,
        original: hit,
        moved: false,
      };
    } else {
      setSelectedId(null);
      setDraft(startDrawing(tool, x, y));
      dragRef.current = { kind: "draw" };
    }
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    if (!drag || !data) return;
    const { x, y } = toImage(e);
    if (drag.kind === "move") {
      const dx = x - drag.startX;
      const dy = y - drag.startY;
      if (!drag.moved && Math.hypot(dx, dy) < data.unit) return;
      drag.moved = true;
      const moved = moveShape(drag.original, dx, dy);
      setLive(shapes.map((s) => (s.id === moved.id ? moved : s)));
      return;
    }
    setDraft((current) => {
      if (!current) return current;
      switch (current.type) {
        case "pen":
        case "highlighter":
          return { ...current, points: [...current.points, [x, y]] };
        case "arrow":
          return { ...current, x2: x, y2: y };
        case "box":
          return { ...current, width: x - current.x, height: y - current.y };
        default:
          return current;
      }
    });
  };

  const onPointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    if (!drag || !data) return;
    dragRef.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (drag.kind === "move") {
      if (drag.moved && live) pushShapes(live);
      setLive(null);
      return;
    }
    if (draft && isWorthKeeping(draft, data.unit)) {
      // A box drawn right to left or upwards is stored the usual way round.
      const kept: Shape =
        draft.type === "box"
          ? {
              ...draft,
              x: Math.min(draft.x, draft.x + draft.width),
              y: Math.min(draft.y, draft.y + draft.height),
              width: Math.abs(draft.width),
              height: Math.abs(draft.height),
            }
          : draft;
      pushShapes([...shapes, kept]);
    }
    setDraft(null);
  };

  // Double-clicking text with the select tool edits it in place.
  const onDoubleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!data || tool !== "select") return;
    const { x, y } = toImage(e);
    const hit = hitTest(shapes, x, y, data.unit * 3);
    if (!hit || hit.type !== "text") return;
    const next: TextDraft = {
      key: ++textKey.current,
      editingId: hit.id,
      x: hit.x,
      y: hit.y,
      color: hit.color,
      size: hit.size,
      value: hit.text,
    };
    latest.current.textDraft = next;
    setTextDraft(next);
    setSelectedId(null);
  };

  if (!data) {
    return (
      <div
        dir={direction}
        data-testid="screenshot-editor"
        className="flex h-screen w-screen flex-col items-center justify-center gap-3 bg-surface p-6 text-ink"
      >
        {loading ? (
          <Loader2 width={20} height={20} className="animate-spin text-muted" />
        ) : error ? (
          <Alert variant="error">{error}</Alert>
        ) : (
          <p className="text-muted">{t("screenshotEditor.empty")}</p>
        )}
      </div>
    );
  }

  const hasSelection = shapes.some((s) => s.id === selectedId);
  const canUndo = history.index > 0;
  const canRedo = history.index < history.stack.length - 1;

  return (
    <div
      dir={direction}
      data-testid="screenshot-editor"
      className="flex h-screen w-screen flex-col bg-surface text-ink"
    >
      <header className="flex items-center gap-3 border-b border-line px-4 py-3">
        <span
          className="ty-mono shrink-0 text-muted"
          title={t("screenshotEditor.takenAt", {
            time: formatOffsetMs(Math.round(data.asset.offset_seconds * 1000)),
          })}
        >
          {formatOffsetMs(Math.round(data.asset.offset_seconds * 1000))}
        </span>
        <Input
          ref={titleRef}
          type="text"
          data-testid="screenshot-title-input"
          value={title}
          maxLength={MAX_TITLE_CHARS}
          onChange={(e) => setTitle(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              void saveAndClose();
            }
          }}
          placeholder={t("screenshotEditor.titlePlaceholder")}
          aria-label={t("screenshotEditor.titleLabel")}
          title={t("screenshotEditor.titleHint")}
          className="min-w-0 flex-1"
          disabled={saving}
        />
      </header>

      <div
        role="toolbar"
        aria-label={t("screenshotEditor.tools.label")}
        className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line px-4 py-2"
      >
        <div className="flex items-center gap-0.5">
          {TOOLS.map(({ id, icon: Icon }) => (
            <Button
              key={id}
              variant="ghost"
              size="sm"
              data-testid={`tool-${id}`}
              aria-pressed={tool === id}
              onClick={() => chooseTool(id)}
              title={t(`screenshotEditor.tools.${id}`)}
              aria-label={t(`screenshotEditor.tools.${id}`)}
              className={
                tool === id ? "bg-wash px-2 text-accent-ink" : "px-2 text-muted"
              }
            >
              <Icon width={15} height={15} />
            </Button>
          ))}
        </div>
        <div className="flex items-center gap-1.5">
          {INK_COLOURS.map((ink, index) => (
            <button
              key={ink}
              type="button"
              data-testid="ink-colour"
              aria-pressed={colour === ink}
              onClick={() => chooseColour(ink)}
              title={t("screenshotEditor.colourOption", { number: index + 1 })}
              aria-label={t("screenshotEditor.colourOption", {
                number: index + 1,
              })}
              style={{ backgroundColor: ink }}
              className={`h-5 w-5 cursor-pointer rounded-full border border-line focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-ink/60 ${
                colour === ink
                  ? "ring-2 ring-accent-ink ring-offset-2 ring-offset-surface"
                  : ""
              }`}
            />
          ))}
        </div>
        <div className="ms-auto flex items-center gap-0.5 text-muted">
          <Button
            variant="ghost"
            size="sm"
            data-testid="annotation-undo"
            onClick={undo}
            disabled={!canUndo}
            title={t("screenshotEditor.undo")}
            aria-label={t("screenshotEditor.undo")}
            className="px-2"
          >
            <Undo2 width={15} height={15} />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            data-testid="annotation-redo"
            onClick={redo}
            disabled={!canRedo}
            title={t("screenshotEditor.redo")}
            aria-label={t("screenshotEditor.redo")}
            className="px-2"
          >
            <Redo2 width={15} height={15} />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            data-testid="annotation-delete"
            onClick={deleteSelected}
            disabled={!hasSelection}
            title={t("screenshotEditor.deleteSelected")}
            aria-label={t("screenshotEditor.deleteSelected")}
            className="px-2"
          >
            <Eraser width={15} height={15} />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            data-testid="annotation-clear"
            onClick={clearAll}
            disabled={shapes.length === 0}
            title={t("screenshotEditor.clear")}
          >
            {t("screenshotEditor.clear")}
          </Button>
        </div>
      </div>

      <main
        ref={stageRef}
        className="flex min-h-0 flex-1 items-center justify-center overflow-hidden bg-wash"
      >
        <div
          className="relative shrink-0"
          style={{ width: data.width * scale, height: data.height * scale }}
        >
          <canvas
            ref={canvasRef}
            data-testid="annotation-canvas"
            data-shape-count={shapes.length}
            data-selected={hasSelection ? selectedId : ""}
            width={data.width}
            height={data.height}
            role="img"
            aria-label={t("screenshotEditor.canvasLabel")}
            onPointerDown={onPointerDown}
            onPointerMove={onPointerMove}
            onPointerUp={onPointerUp}
            onPointerCancel={onPointerUp}
            onDoubleClick={onDoubleClick}
            // Keeps the focus in the text being typed when the next piece
            // of text is placed.
            onMouseDown={(e) => {
              if (tool === "text") e.preventDefault();
            }}
            // A ring, not a border: a border would shift the picture inside
            // the box that pointer positions are measured against.
            className={`block h-full w-full touch-none ring-1 ring-line ${
              tool === "select"
                ? "cursor-default"
                : tool === "text"
                  ? "cursor-text"
                  : "cursor-crosshair"
            }`}
          />
          {textDraft && (
            <input
              key={textDraft.key}
              type="text"
              autoFocus
              data-testid="annotation-text-input"
              value={textDraft.value}
              onChange={(e) => {
                const next = { ...textDraft, value: e.target.value };
                latest.current.textDraft = next;
                setTextDraft(next);
              }}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  commitText(textDraft.key);
                } else if (e.key === "Escape") {
                  // Leaves the text as it was; never closes the window.
                  e.preventDefault();
                  e.stopPropagation();
                  e.nativeEvent.stopImmediatePropagation();
                  latest.current.textDraft = null;
                  setTextDraft(null);
                }
              }}
              onBlur={() => commitText(textDraft.key)}
              placeholder={t("screenshotEditor.textPlaceholder")}
              aria-label={t("screenshotEditor.tools.text")}
              style={{
                left: textDraft.x * scale,
                top: textDraft.y * scale,
                color: textDraft.color,
                font: textFont(Math.max(11, textDraft.size * scale)),
                lineHeight: 1.25,
                width: `max(8rem, ${textDraft.value.length + 2}ch)`,
                maxWidth: `calc(100% - ${textDraft.x * scale}px)`,
              }}
              className="absolute border border-dashed border-ink/60 bg-surface/70 p-0 outline-none placeholder:text-muted"
            />
          )}
        </div>
      </main>

      {error && (
        <Alert variant="error" contained>
          {error}
        </Alert>
      )}

      <footer className="flex items-center justify-between gap-3 border-t border-line px-4 py-3">
        {confirmingDiscard ? (
          <div className="flex items-center gap-2">
            <span className="text-muted">
              {t("screenshotEditor.discardConfirm")}
            </span>
            <Button
              variant="danger"
              size="sm"
              data-testid="screenshot-discard-confirm"
              onClick={discard}
            >
              {t("screenshotEditor.discardYes")}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setConfirmingDiscard(false)}
            >
              {t("screenshotEditor.discardNo")}
            </Button>
          </div>
        ) : (
          <Button
            variant="danger-ghost"
            data-testid="screenshot-discard"
            onClick={() => setConfirmingDiscard(true)}
            disabled={saving}
          >
            <Trash2 width={15} height={15} />
            {t("screenshotEditor.discard")}
          </Button>
        )}
        <div className="flex items-center gap-3">
          <span data-testid="annotation-count" className="text-muted">
            {t("screenshotEditor.annotationCount", { count: shapes.length })}
          </span>
          <Button
            variant="primary"
            data-testid="screenshot-save"
            onClick={() => void saveAndClose()}
            disabled={saving}
          >
            {saving && (
              <Loader2 width={15} height={15} className="animate-spin" />
            )}
            {saving ? t("screenshotEditor.saving") : t("screenshotEditor.save")}
          </Button>
        </div>
      </footer>
    </div>
  );
};

export default ScreenshotEditorApp;
