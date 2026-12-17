import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  SIMPLE_SPLIT_DEFAULT_WIDTH,
  SIMPLE_SPLIT_DIVIDER_WIDTH,
  SIMPLE_SPLIT_MIN_LEFT,
  SIMPLE_SPLIT_MIN_RIGHT,
  useUiStore,
} from "@/store/useUiStore";
import { SimpleSplit } from "./SimpleSplit";

let mockContainerWidth = 1000;
let resizeCallbacks: Array<() => void> = [];

function firePointer(target: EventTarget, type: string, clientX: number) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX });
  Object.defineProperty(event, "pointerId", { value: 1 });
  target.dispatchEvent(event);
}

beforeEach(() => {
  mockContainerWidth = 1000;
  resizeCallbacks = [];
  localStorage.clear();
  useUiStore.setState({ simpleSplitWidth: SIMPLE_SPLIT_DEFAULT_WIDTH });

  vi.stubGlobal(
    "ResizeObserver",
    class {
      private cb: () => void;
      constructor(cb: () => void) {
        this.cb = cb;
        resizeCallbacks.push(cb);
      }
      observe() {}
      unobserve() {}
      disconnect() {
        resizeCallbacks = resizeCallbacks.filter((item) => item !== this.cb);
      }
    },
  );

  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const isRoot = this.firstElementChild?.hasAttribute("data-simple-split-left");
    const width = isRoot ? mockContainerWidth : 0;
    return {
      width,
      height: 700,
      top: 0,
      left: 0,
      right: width,
      bottom: 700,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    };
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.body.style.cursor = "";
  document.body.style.userSelect = "";
});

describe("SimpleSplit", () => {
  it("默认左栏加宽至 420px，拖动分隔线可双向限位并在松手后持久化", () => {
    const { container } = render(<SimpleSplit controls={<div>配置</div>} stage={<div>舞台</div>} />);
    const leftPane = container.querySelector<HTMLElement>("[data-simple-split-left]")!;
    const separator = screen.getByRole("separator");

    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe(`${SIMPLE_SPLIT_DEFAULT_WIDTH}px`);

    // 向右拖过头：应被右栏最小宽度限制住
    const maxLeft = mockContainerWidth - SIMPLE_SPLIT_MIN_RIGHT - SIMPLE_SPLIT_DIVIDER_WIDTH;
    act(() => {
      firePointer(separator, "pointerdown", 420);
      firePointer(window, "pointermove", 900);
    });
    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe(`${maxLeft}px`);
    expect(document.body.style.cursor).toBe("col-resize");

    // 向左拖过头：应被左栏最小宽度限制住
    act(() => {
      firePointer(window, "pointermove", 100);
    });
    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe(`${SIMPLE_SPLIT_MIN_LEFT}px`);

    // 停在合法目标并松手：写入 store 与 localStorage，并恢复光标
    act(() => {
      firePointer(window, "pointermove", 500);
      firePointer(window, "pointerup", 500);
    });
    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe("500px");
    expect(useUiStore.getState().simpleSplitWidth).toBe(500);
    expect(localStorage.getItem("sayItSimpleSplitWidth")).toBe("500");
    expect(document.body.style.cursor).toBe("");
  });

  it("窗口变窄时临时收敛左栏以保护右栏最小宽度，变宽后恢复用户偏好", () => {
    useUiStore.getState().setSimpleSplitWidth(560);
    const { container } = render(<SimpleSplit controls={<div>配置</div>} stage={<div>舞台</div>} />);
    const leftPane = container.querySelector<HTMLElement>("[data-simple-split-left]")!;

    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe("560px");

    mockContainerWidth = 820;
    act(() => {
      resizeCallbacks.forEach((cb) => cb());
    });
    const expectedClamped = 820 - SIMPLE_SPLIT_MIN_RIGHT - SIMPLE_SPLIT_DIVIDER_WIDTH;
    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe(`${expectedClamped}px`);
    expect(useUiStore.getState().simpleSplitWidth).toBe(560);

    mockContainerWidth = 1100;
    act(() => {
      resizeCallbacks.forEach((cb) => cb());
    });
    expect(leftPane.style.getPropertyValue("--simple-left-w")).toBe("560px");
  });

  it("支持双击恢复默认宽度及键盘方向键微调", () => {
    render(<SimpleSplit controls={<div>配置</div>} stage={<div>舞台</div>} />);
    const separator = screen.getByRole("separator");

    fireEvent.keyDown(separator, { key: "ArrowRight" });
    expect(useUiStore.getState().simpleSplitWidth).toBe(SIMPLE_SPLIT_DEFAULT_WIDTH + 16);

    fireEvent.keyDown(separator, { key: "Home" });
    expect(useUiStore.getState().simpleSplitWidth).toBe(SIMPLE_SPLIT_MIN_LEFT);

    fireEvent.keyDown(separator, { key: "End" });
    expect(useUiStore.getState().simpleSplitWidth).toBe(
      mockContainerWidth - SIMPLE_SPLIT_MIN_RIGHT - SIMPLE_SPLIT_DIVIDER_WIDTH,
    );

    fireEvent.doubleClick(separator);
    expect(useUiStore.getState().simpleSplitWidth).toBe(SIMPLE_SPLIT_DEFAULT_WIDTH);
  });
});
