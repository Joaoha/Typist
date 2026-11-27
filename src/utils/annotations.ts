/**
 * Annotations drawn on a meeting screenshot.
 *
 * They are stored as data beside the original image (never burnt into it),
 * with every coordinate in the pixels of the original, so a screenshot can
 * be reopened and each annotation moved, changed or removed. The flattened
 * picture shown in the timeline and sent to agents is rendered from the
 * original plus this document.
 */

export type Point = [number, number];

interface ShapeBase {
  id: string;
  /** CSS colour of the ink. */
  color: string;
  /** Stroke width, or the font size for text, in image pixels. */
  size: number;
}

export interface StrokeShape extends ShapeBase {
  type: "pen" | "highlighter";
  points: Point[];
}

export interface ArrowShape extends ShapeBase {
  type: "arrow";
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface BoxShape extends ShapeBase {
  type: "box";
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface TextShape extends ShapeBase {
  type: "text";
  /** Top left corner of the first line. */
  x: number;
  y: number;
  text: string;
}

export type Shape = StrokeShape | ArrowShape | BoxShape | TextShape;

export type DrawTool = Shape["type"];
export type Tool = "select" | DrawTool;

export const DRAW_TOOLS: DrawTool[] = [
  "pen",
  "arrow",
  "box",
  "highlighter",
  "text",
];

export const ANNOTATION_VERSION = 1;

/** Ink colours offered by the editor; the first is the default. */
export const INK_COLOURS = [
  "#e5484d",
  "#ffc53d",
  "#30a46c",
  "#0090ff",
  "#111111",
  "#ffffff",
] as const;

export const DEFAULT_INK = INK_COLOURS[0];
export const HIGHLIGHTER_INK = INK_COLOURS[1];

/** How see-through a highlighter stroke is. */
export const HIGHLIGHTER_ALPHA = 0.4;

const TEXT_FONT_STACK = '"Hanken Grotesk", system-ui, sans-serif';
const TEXT_LINE_HEIGHT = 1.25;

export const textFont = (size: number): string =>
  `600 ${size}px ${TEXT_FONT_STACK}`;

/**
 * The base stroke width for an image, in image pixels: thin on a small snip,
 * thicker on a 4K capture, so ink looks the same once the image is fitted
 * to a window.
 */
export const strokeUnit = (width: number, height: number): number =>
  Math.min(12, Math.max(2, Math.round(Math.max(width, height) / 450)));

/** The `size` a new shape of `tool` gets on an image with stroke `unit`. */
export const toolSize = (tool: DrawTool, unit: number): number => {
  switch (tool) {
    case "highlighter":
      return unit * 7;
    case "text":
      return unit * 8;
    case "arrow":
      return unit * 1.5;
    default:
      return unit;
  }
};

const isNumber = (value: unknown): value is number =>
  typeof value === "number" && Number.isFinite(value);

const isPoint = (value: unknown): value is Point =>
  Array.isArray(value) &&
  value.length === 2 &&
  isNumber(value[0]) &&
  isNumber(value[1]);

const parseShape = (raw: unknown, index: number): Shape | null => {
  if (typeof raw !== "object" || raw === null) return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.color !== "string" || !isNumber(r.size) || r.size <= 0) {
    return null;
  }
  const base = {
    id: typeof r.id === "string" && r.id ? r.id : `shape-${index}`,
    color: r.color,
    size: r.size,
  };
  switch (r.type) {
    case "pen":
    case "highlighter": {
      if (!Array.isArray(r.points) || r.points.length === 0) return null;
      if (!r.points.every(isPoint)) return null;
      return { ...base, type: r.type, points: r.points as Point[] };
    }
    case "arrow":
      if (![r.x1, r.y1, r.x2, r.y2].every(isNumber)) return null;
      return {
        ...base,
        type: "arrow",
        x1: r.x1 as number,
        y1: r.y1 as number,
        x2: r.x2 as number,
        y2: r.y2 as number,
      };
    case "box":
      if (![r.x, r.y, r.width, r.height].every(isNumber)) return null;
      return {
        ...base,
        type: "box",
        x: r.x as number,
        y: r.y as number,
        width: r.width as number,
        height: r.height as number,
      };
    case "text":
      if (!isNumber(r.x) || !isNumber(r.y) || typeof r.text !== "string") {
        return null;
      }
      if (r.text.trim() === "") return null;
      return { ...base, type: "text", x: r.x, y: r.y, text: r.text };
    default:
      return null;
  }
};

/**
 * Read a stored annotation document. Anything that is not a shape this
 * version understands is left out rather than failing the whole document,
 * and ids are made unique so every shape can be selected.
 */
export const parseAnnotations = (json: string | null | undefined): Shape[] => {
  if (!json) return [];
  let doc: unknown;
  try {
    doc = JSON.parse(json);
  } catch {
    return [];
  }
  if (typeof doc !== "object" || doc === null) return [];
  const shapes = (doc as { shapes?: unknown }).shapes;
  if (!Array.isArray(shapes)) return [];
  const seen = new Set<string>();
  const parsed: Shape[] = [];
  shapes.forEach((raw, index) => {
    const shape = parseShape(raw, index);
    if (!shape) return;
    while (seen.has(shape.id)) shape.id = `${shape.id}-${index}`;
    seen.add(shape.id);
    parsed.push(shape);
  });
  return parsed;
};

const round1 = (value: number): number => Math.round(value * 10) / 10;

const compactShape = (shape: Shape): Shape => {
  switch (shape.type) {
    case "pen":
    case "highlighter":
      return {
        ...shape,
        points: shape.points.map(([x, y]) => [round1(x), round1(y)]),
      };
    case "arrow":
      return {
        ...shape,
        x1: round1(shape.x1),
        y1: round1(shape.y1),
        x2: round1(shape.x2),
        y2: round1(shape.y2),
      };
    case "box":
      return {
        ...shape,
        x: round1(shape.x),
        y: round1(shape.y),
        width: round1(shape.width),
        height: round1(shape.height),
      };
    case "text":
      return { ...shape, x: round1(shape.x), y: round1(shape.y) };
  }
};

/** The document to store, or `null` when nothing is drawn. */
export const serializeAnnotations = (shapes: Shape[]): string | null => {
  if (shapes.length === 0) return null;
  return JSON.stringify({
    version: ANNOTATION_VERSION,
    shapes: shapes.map(compactShape),
  });
};

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Width of a text shape. Estimated unless `measure` is given. */
const textWidth = (
  shape: TextShape,
  measure?: (text: string, font: string) => number,
): number => {
  const lines = shape.text.split("\n");
  const widths = lines.map((line) =>
    measure
      ? measure(line, textFont(shape.size))
      : line.length * shape.size * 0.56,
  );
  return Math.max(shape.size, ...widths);
};

/** The box around a shape, ink included. */
export const shapeBounds = (
  shape: Shape,
  measure?: (text: string, font: string) => number,
): Bounds => {
  const pad = shape.type === "text" ? 0 : shape.size / 2;
  let left: number, top: number, right: number, bottom: number;
  switch (shape.type) {
    case "pen":
    case "highlighter": {
      const xs = shape.points.map((p) => p[0]);
      const ys = shape.points.map((p) => p[1]);
      left = Math.min(...xs);
      right = Math.max(...xs);
      top = Math.min(...ys);
      bottom = Math.max(...ys);
      break;
    }
    case "arrow":
      left = Math.min(shape.x1, shape.x2);
      right = Math.max(shape.x1, shape.x2);
      top = Math.min(shape.y1, shape.y2);
      bottom = Math.max(shape.y1, shape.y2);
      break;
    case "box":
      left = Math.min(shape.x, shape.x + shape.width);
      right = Math.max(shape.x, shape.x + shape.width);
      top = Math.min(shape.y, shape.y + shape.height);
      bottom = Math.max(shape.y, shape.y + shape.height);
      break;
    case "text":
      left = shape.x;
      top = shape.y;
      right = shape.x + textWidth(shape, measure);
      bottom =
        shape.y + shape.text.split("\n").length * shape.size * TEXT_LINE_HEIGHT;
      break;
  }
  return {
    x: left - pad,
    y: top - pad,
    width: right - left + pad * 2,
    height: bottom - top + pad * 2,
  };
};

const distanceToSegment = (
  px: number,
  py: number,
  ax: number,
  ay: number,
  bx: number,
  by: number,
): number => {
  const dx = bx - ax;
  const dy = by - ay;
  const lengthSq = dx * dx + dy * dy;
  const t =
    lengthSq === 0
      ? 0
      : Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / lengthSq));
  return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
};

const hitsShape = (
  shape: Shape,
  x: number,
  y: number,
  tolerance: number,
): boolean => {
  const reach = shape.size / 2 + tolerance;
  switch (shape.type) {
    case "pen":
    case "highlighter": {
      const points = shape.points;
      if (points.length === 1) {
        return Math.hypot(x - points[0][0], y - points[0][1]) <= reach;
      }
      for (let i = 1; i < points.length; i++) {
        const [ax, ay] = points[i - 1];
        const [bx, by] = points[i];
        if (distanceToSegment(x, y, ax, ay, bx, by) <= reach) return true;
      }
      return false;
    }
    case "arrow":
      return (
        distanceToSegment(x, y, shape.x1, shape.y1, shape.x2, shape.y2) <=
        Math.max(reach, shape.size * 2)
      );
    case "box": {
      // The outline, not the inside: what is boxed stays clickable.
      const b = shapeBounds({ ...shape, size: 0 });
      const edges: [number, number, number, number][] = [
        [b.x, b.y, b.x + b.width, b.y],
        [b.x + b.width, b.y, b.x + b.width, b.y + b.height],
        [b.x + b.width, b.y + b.height, b.x, b.y + b.height],
        [b.x, b.y + b.height, b.x, b.y],
      ];
      return edges.some(
        ([ax, ay, bx, by]) => distanceToSegment(x, y, ax, ay, bx, by) <= reach,
      );
    }
    case "text": {
      const b = shapeBounds(shape);
      return (
        x >= b.x - tolerance &&
        x <= b.x + b.width + tolerance &&
        y >= b.y - tolerance &&
        y <= b.y + b.height + tolerance
      );
    }
  }
};

/** The topmost shape under a point, if any. */
export const hitTest = (
  shapes: Shape[],
  x: number,
  y: number,
  tolerance: number,
): Shape | null => {
  for (let i = shapes.length - 1; i >= 0; i--) {
    if (hitsShape(shapes[i], x, y, tolerance)) return shapes[i];
  }
  return null;
};

/** A copy of `shape` moved by (`dx`, `dy`). */
export const moveShape = (shape: Shape, dx: number, dy: number): Shape => {
  switch (shape.type) {
    case "pen":
    case "highlighter":
      return {
        ...shape,
        points: shape.points.map(([x, y]) => [x + dx, y + dy]),
      };
    case "arrow":
      return {
        ...shape,
        x1: shape.x1 + dx,
        y1: shape.y1 + dy,
        x2: shape.x2 + dx,
        y2: shape.y2 + dy,
      };
    case "box":
    case "text":
      return { ...shape, x: shape.x + dx, y: shape.y + dy };
  }
};

/** Whether a just-drawn shape is big enough to keep (not a stray click). */
export const isWorthKeeping = (shape: Shape, unit: number): boolean => {
  switch (shape.type) {
    case "pen":
    case "highlighter":
      return shape.points.length > 0;
    case "arrow":
      return Math.hypot(shape.x2 - shape.x1, shape.y2 - shape.y1) >= unit * 3;
    case "box":
      return (
        Math.abs(shape.width) >= unit * 2 && Math.abs(shape.height) >= unit * 2
      );
    case "text":
      return shape.text.trim() !== "";
  }
};

const drawStroke = (ctx: CanvasRenderingContext2D, shape: StrokeShape) => {
  ctx.lineWidth = shape.size;
  ctx.lineCap = shape.type === "highlighter" ? "butt" : "round";
  ctx.lineJoin = "round";
  ctx.beginPath();
  const [first, ...rest] = shape.points;
  ctx.moveTo(first[0], first[1]);
  if (rest.length === 0) {
    // A dot: a zero-length line with round caps.
    ctx.lineCap = "round";
    ctx.lineTo(first[0] + 0.01, first[1]);
  }
  for (const [x, y] of rest) ctx.lineTo(x, y);
  ctx.stroke();
};

const drawArrow = (ctx: CanvasRenderingContext2D, shape: ArrowShape) => {
  const { x1, y1, x2, y2, size } = shape;
  const length = Math.hypot(x2 - x1, y2 - y1);
  if (length === 0) return;
  const head = Math.min(size * 4.5, length * 0.6);
  const angle = Math.atan2(y2 - y1, x2 - x1);
  // The line stops inside the head, so its square end never shows.
  const baseX = x2 - Math.cos(angle) * head * 0.8;
  const baseY = y2 - Math.sin(angle) * head * 0.8;
  ctx.lineWidth = size;
  ctx.lineCap = "round";
  ctx.beginPath();
  ctx.moveTo(x1, y1);
  ctx.lineTo(baseX, baseY);
  ctx.stroke();
  const spread = Math.PI / 7;
  ctx.beginPath();
  ctx.moveTo(x2, y2);
  ctx.lineTo(
    x2 - Math.cos(angle - spread) * head,
    y2 - Math.sin(angle - spread) * head,
  );
  ctx.lineTo(
    x2 - Math.cos(angle + spread) * head,
    y2 - Math.sin(angle + spread) * head,
  );
  ctx.closePath();
  ctx.fill();
};

const drawText = (ctx: CanvasRenderingContext2D, shape: TextShape) => {
  ctx.font = textFont(shape.size);
  ctx.textBaseline = "top";
  // A thin outline in the opposite tone keeps text readable on any picture.
  ctx.lineJoin = "round";
  ctx.lineWidth = Math.max(2, shape.size / 6);
  ctx.strokeStyle = shape.color.toLowerCase() === "#ffffff" ? "#111" : "#fff";
  shape.text.split("\n").forEach((line, index) => {
    const y = shape.y + index * shape.size * TEXT_LINE_HEIGHT;
    ctx.strokeText(line, shape.x, y);
    ctx.fillText(line, shape.x, y);
  });
};

/** Draw the shapes, in order, in image pixel coordinates. */
export const drawShapes = (
  ctx: CanvasRenderingContext2D,
  shapes: Shape[],
): void => {
  for (const shape of shapes) {
    ctx.save();
    ctx.strokeStyle = shape.color;
    ctx.fillStyle = shape.color;
    ctx.globalAlpha = shape.type === "highlighter" ? HIGHLIGHTER_ALPHA : 1;
    switch (shape.type) {
      case "pen":
      case "highlighter":
        drawStroke(ctx, shape);
        break;
      case "arrow":
        drawArrow(ctx, shape);
        break;
      case "box":
        ctx.lineWidth = shape.size;
        ctx.lineJoin = "round";
        ctx.strokeRect(shape.x, shape.y, shape.width, shape.height);
        break;
      case "text":
        drawText(ctx, shape);
        break;
    }
    ctx.restore();
  }
};

/**
 * The original image with the shapes drawn on it, as a PNG of the original's
 * size (base64, no data URL prefix). This is the flattened copy that the
 * timeline, the export and the Agent System send use.
 */
export const renderFlattened = (
  image: CanvasImageSource,
  width: number,
  height: number,
  shapes: Shape[],
): string => {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("No 2D canvas is available");
  ctx.drawImage(image, 0, 0, width, height);
  drawShapes(ctx, shapes);
  return canvas.toDataURL("image/png").replace(/^data:image\/png;base64,/, "");
};

let nextShapeNumber = 0;

/** An id for a new shape, unique within this window. */
export const newShapeId = (): string =>
  `s${Date.now().toString(36)}${(nextShapeNumber++).toString(36)}`;
