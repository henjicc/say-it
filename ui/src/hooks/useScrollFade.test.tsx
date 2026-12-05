import { useRef } from "react";
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useScrollFade } from "./useScrollFade";

function Demo({
  scrollHeight,
  clientHeight,
  initialTop = 0,
  mounted = true,
}: {
  scrollHeight: number;
  clientHeight: number;
  initialTop?: number;
  mounted?: boolean;
}) {
  const scrollFadeRef = useScrollFade<HTMLDivElement>();
  if (!mounted) return null;
  return (
    <div
      ref={(node) => {
        if (node) {
          Object.defineProperty(node, "scrollHeight", { value: scrollHeight, configurable: true });
          Object.defineProperty(node, "clientHeight", { value: clientHeight, configurable: true });
          node.scrollTop = initialTop;
        }
        scrollFadeRef(node);
      }}
      data-testid="scroller"
      className="scroll-fade overflow-y-auto"
    />
  );
}

describe("useScrollFade", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("toggles top and bottom edge fade attributes strictly according to scroll position", () => {
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      cb(0);
      return 1;
    });

    const { getByTestId } = render(<Demo scrollHeight={500} clientHeight={200} initialTop={0} />);
    const el = getByTestId("scroller");
    expect(el.dataset.scrollable).toBe("true");
    expect(el.dataset.fadeTop).toBeUndefined();
    expect(el.dataset.fadeBottom).toBe("true");

    el.scrollTop = 100;
    fireEvent.scroll(el);
    expect(el.dataset.fadeTop).toBe("true");
    expect(el.dataset.fadeBottom).toBe("true");

    el.scrollTop = 300;
    fireEvent.scroll(el);
    expect(el.dataset.fadeTop).toBe("true");
    expect(el.dataset.fadeBottom).toBeUndefined();
  });

  it("adds no edge fade when content fits without scrolling", () => {
    const { getByTestId } = render(<Demo scrollHeight={200} clientHeight={200} initialTop={0} />);
    const el = getByTestId("scroller");
    expect(el.dataset.scrollable).toBeUndefined();
    expect(el.dataset.fadeTop).toBeUndefined();
    expect(el.dataset.fadeBottom).toBeUndefined();
  });

  it("attaches listeners when a conditionally rendered container mounts later", () => {
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      cb(0);
      return 1;
    });

    const { rerender, getByTestId } = render(
      <Demo scrollHeight={500} clientHeight={200} initialTop={0} mounted={false} />,
    );
    rerender(<Demo scrollHeight={500} clientHeight={200} initialTop={0} mounted={true} />);

    const el = getByTestId("scroller");
    expect(el.dataset.fadeTop).toBeUndefined();
    expect(el.dataset.fadeBottom).toBe("true");

    el.scrollTop = 120;
    fireEvent.scroll(el);
    expect(el.dataset.fadeTop).toBe("true");
    expect(el.dataset.fadeBottom).toBe("true");
  });

  it("writes fade attributes to an external shell target ref when provided", () => {
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      cb(0);
      return 1;
    });

    function ShellDemo() {
      const shellRef = useRef<HTMLDivElement>(null);
      const viewportRef = useScrollFade<HTMLDivElement>(undefined, shellRef);
      return (
        <div ref={shellRef} data-testid="shell">
          <div
            ref={(node) => {
              if (node) {
                Object.defineProperty(node, "scrollHeight", { value: 600, configurable: true });
                Object.defineProperty(node, "clientHeight", { value: 240, configurable: true });
                node.scrollTop = 0;
              }
              viewportRef(node);
            }}
            data-testid="viewport"
          />
        </div>
      );
    }

    const { getByTestId } = render(<ShellDemo />);
    const shell = getByTestId("shell");
    const viewport = getByTestId("viewport");
    expect(shell.dataset.fadeTop).toBeUndefined();
    expect(shell.dataset.fadeBottom).toBe("true");
    expect(viewport.dataset.fadeBottom).toBeUndefined();

    viewport.scrollTop = 360;
    fireEvent.scroll(viewport);
    expect(shell.dataset.fadeTop).toBe("true");
    expect(shell.dataset.fadeBottom).toBeUndefined();
  });

  it("defers data-fade-ready until after initial paint frames so mount does not trigger mask transition", () => {
    const queue: FrameRequestCallback[] = [];
    vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      queue.push(cb);
      return queue.length;
    });

    const { getByTestId } = render(<Demo scrollHeight={500} clientHeight={200} initialTop={0} />);
    const el = getByTestId("scroller");
    expect(el.dataset.scrollable).toBe("true");
    expect(el.dataset.fadeBottom).toBe("true");
    expect(el.dataset.fadeReady).toBeUndefined();

    // 第一帧回调仍在首帧绘制前，不应提前开启过渡
    queue.shift()?.(16);
    expect(el.dataset.fadeReady).toBeUndefined();

    // 第二帧后启用后续滚动的平滑过渡
    queue.shift()?.(32);
    expect(el.dataset.fadeReady).toBe("true");
  });
});
