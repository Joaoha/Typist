import { describe, expect, test } from "bun:test";
import {
  hitTest,
  isWorthKeeping,
  moveShape,
  parseAnnotations,
  serializeAnnotations,
  shapeBounds,
  strokeUnit,
  toolSize,
  type Shape,
} from "../../src/utils/annotations";

const arrow: Shape = {
  id: "a",
  type: "arrow",
  color: "#e5484d",
  size: 3,
  x1: 100,
  y1: 100,
  x2: 300,
  y2: 100,
};

const box: Shape = {
  id: "b",
  type: "box",
  color: "#0090ff",
  size: 2,
  x: 400,
  y: 200,
  width: 200,
  height: 150,
};

const pen: Shape = {
  id: "p",
  type: "pen",
  color: "#111111",
  size: 2,
  points: [
    [10, 10],
    [20, 20],
    [30, 10],
  ],
};

const text: Shape = {
  id: "t",
  type: "text",
  color: "#e5484d",
  size: 16,
  x: 50,
  y: 300,
  text: "Blocked",
};

describe("annotation documents", () => {
  test("round-trip through JSON with every shape still editable", () => {
    const json = serializeAnnotations([arrow, box, pen, text]);
    expect(json).not.toBeNull();
    expect(JSON.parse(json as string).version).toBe(1);
    expect(parseAnnotations(json)).toEqual([arrow, box, pen, text]);
  });

  test("nothing drawn is stored as no document at all", () => {
    expect(serializeAnnotations([])).toBeNull();
    expect(parseAnnotations(null)).toEqual([]);
    expect(parseAnnotations("")).toEqual([]);
  });

  test("coordinates are kept to a tenth of a pixel", () => {
    const moved = moveShape(arrow, 0.123456, 0.987654);
    const [stored] = parseAnnotations(serializeAnnotations([moved]));
    expect(stored).toMatchObject({ x1: 100.1, y1: 101, x2: 300.1, y2: 101 });
  });

  test("what is not a known shape is left out, not fatal", () => {
    const json = JSON.stringify({
      version: 1,
      shapes: [
        arrow,
        { type: "sticker", color: "#fff", size: 2 },
        { ...box, width: "wide" },
        { ...pen, points: [[1, "2"]] },
        { ...text, text: "   " },
        { ...arrow, size: 0 },
        null,
        "arrow",
        box,
      ],
    });
    expect(parseAnnotations(json).map((s) => s.id)).toEqual(["a", "b"]);
    for (const bad of ["not json", "[]", '{"shapes":{}}', "42"]) {
      expect(parseAnnotations(bad)).toEqual([]);
    }
  });

  test("ids are made unique so each shape can be selected", () => {
    const json = JSON.stringify({
      shapes: [arrow, { ...box, id: "a" }, { ...pen, id: undefined }],
    });
    const ids = parseAnnotations(json).map((s) => s.id);
    expect(new Set(ids).size).toBe(3);
    expect(ids[0]).toBe("a");
  });
});

describe("selecting and moving", () => {
  test("a shape is hit on its ink, the topmost first", () => {
    const shapes = [arrow, box, pen, text];
    expect(hitTest(shapes, 200, 101, 4)?.id).toBe("a");
    expect(hitTest(shapes, 200, 140, 4)).toBeNull();
    // A box is hit on its outline; what it frames stays clickable.
    expect(hitTest(shapes, 400, 275, 4)?.id).toBe("b");
    expect(hitTest(shapes, 600, 350, 4)?.id).toBe("b");
    expect(hitTest(shapes, 500, 275, 4)).toBeNull();
    expect(hitTest(shapes, 20, 19, 4)?.id).toBe("p");
    expect(hitTest(shapes, 60, 310, 4)?.id).toBe("t");
    // Two shapes under the point: the one drawn last wins.
    const over = { ...arrow, id: "over" };
    expect(hitTest([arrow, over], 200, 100, 4)?.id).toBe("over");
    expect(hitTest([], 0, 0, 4)).toBeNull();
  });

  test("moving shifts every coordinate and leaves the original alone", () => {
    expect(moveShape(arrow, 10, -5)).toMatchObject({
      x1: 110,
      y1: 95,
      x2: 310,
      y2: 95,
    });
    expect(moveShape(box, 1, 2)).toMatchObject({ x: 401, y: 202, width: 200 });
    expect(moveShape(text, -50, 0)).toMatchObject({ x: 0, y: 300 });
    const moved = moveShape(pen, 5, 5);
    expect(moved.type === "pen" && moved.points).toEqual([
      [15, 15],
      [25, 25],
      [35, 15],
    ]);
    expect(pen.type === "pen" && pen.points[0]).toEqual([10, 10]);
    expect(arrow).toMatchObject({ x1: 100, y1: 100 });
  });

  test("bounds include the ink, whichever way a box was drawn", () => {
    expect(shapeBounds(arrow)).toEqual({
      x: 98.5,
      y: 98.5,
      width: 203,
      height: 3,
    });
    const backwards: Shape = {
      ...box,
      x: 600,
      y: 350,
      width: -200,
      height: -150,
    };
    expect(shapeBounds(backwards)).toEqual(shapeBounds(box));
    const measured = shapeBounds(text, () => 70);
    expect(measured).toEqual({ x: 50, y: 300, width: 70, height: 20 });
  });
});

describe("drawing", () => {
  test("stroke width follows the size of the picture", () => {
    expect(strokeUnit(300, 200)).toBe(2);
    expect(strokeUnit(1920, 1080)).toBe(4);
    expect(strokeUnit(3840, 2160)).toBe(9);
    expect(strokeUnit(20000, 100)).toBe(12);
    expect(toolSize("pen", 4)).toBe(4);
    expect(toolSize("highlighter", 4)).toBeGreaterThan(toolSize("arrow", 4));
    expect(toolSize("text", 4)).toBe(32);
  });

  test("a stray click is not kept as an arrow or a box", () => {
    expect(isWorthKeeping({ ...arrow, x2: 102, y2: 101 }, 2)).toBe(false);
    expect(isWorthKeeping(arrow, 2)).toBe(true);
    expect(isWorthKeeping({ ...box, width: 3, height: 80 }, 2)).toBe(false);
    expect(isWorthKeeping({ ...box, width: -40, height: -30 }, 2)).toBe(true);
    // One point of pen is a dot, which is a mark worth keeping.
    expect(isWorthKeeping({ ...pen, points: [[5, 5]] } as Shape, 2)).toBe(true);
    expect(isWorthKeeping({ ...text, text: " " } as Shape, 2)).toBe(false);
  });
});
