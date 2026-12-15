import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Modal } from "./Modal";

const ANIMATION_END = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";

describe("Modal body layout", () => {
  afterEach(cleanup);

  it("keeps normal dialogs scrollable with default padding and unified footer", () => {
    render(
      <Modal open onClose={() => undefined} title="普通弹窗" footer={<button>完成</button>}>
        <p>正文</p>
      </Modal>,
    );
    expect(screen.getByText("正文").parentElement).toHaveClass("overflow-y-auto", "p-5");
    expect(screen.getByRole("heading").parentElement).toHaveClass("shrink-0", "px-5");
    expect(screen.getByRole("button", { name: "完成" }).parentElement).toHaveClass("shrink-0", "border-t", "px-5");
  });

  it("portals viewport modals directly under document.body while keeping container modals inline", () => {
    const { container } = render(
      <div data-testid="scroll-clip-host">
        <Modal open onClose={() => undefined} ariaLabel="视口弹窗"><p>视口正文</p></Modal>
        <Modal open scope="container" onClose={() => undefined} ariaLabel="容器弹窗"><p>容器正文</p></Modal>
      </div>,
    );
    const host = container.querySelector('[data-testid="scroll-clip-host"]')!;
    const viewportDialog = screen.getByRole("dialog", { name: "视口弹窗" });
    const containerDialog = screen.getByRole("dialog", { name: "容器弹窗" });
    expect(host.contains(viewportDialog)).toBe(false);
    expect(viewportDialog.parentElement?.parentElement).toBe(document.body);
    expect(host.contains(containerDialog)).toBe(true);
  });

  it("supports flush workspace dialogs via padded={false} and retains custom layout during exit", () => {
    const view = render(
      <Modal open onClose={() => undefined} padded={false} bodyClassName="flex overflow-hidden">
        <p>固定布局</p>
      </Modal>,
    );
    const body = screen.getByText("固定布局").parentElement;
    expect(body).toHaveClass("flex", "overflow-hidden");
    expect(body).not.toHaveClass("overflow-y-auto", "p-5");
    view.rerender(<Modal open={false} onClose={() => undefined}><p>已关闭</p></Modal>);
    expect(screen.getByText("固定布局").parentElement).toBe(body);
    expect(body).toHaveClass("overflow-hidden");
  });
  it("keeps scrim and panel as sibling compositor layers without backdrop blur and unmounts on exit animation end", () => {
    const view = render(
      <Modal open onClose={() => undefined} ariaLabel="独立层弹窗">
        <p>内容</p>
      </Modal>,
    );
    const dialog = screen.getByRole("dialog", { name: "独立层弹窗" });
    const host = dialog.parentElement!;
    const scrim = host.querySelector(".modal-scrim")!;
    expect(scrim).toBeInTheDocument();
    expect(scrim.contains(dialog)).toBe(false);
    expect(scrim.className).not.toContain("backdrop-blur");
    expect(host.className).not.toContain("backdrop-blur");
    expect(dialog).toHaveAttribute("data-state", "open");

    view.rerender(
      <Modal open={false} onClose={() => undefined} ariaLabel="独立层弹窗">
        <p>内容</p>
      </Modal>,
    );
    expect(host).toHaveClass("pointer-events-none");
    expect(dialog).toHaveAttribute("data-state", "closed");
    fireEvent(dialog, new Event(ANIMATION_END, { bubbles: true }));
    expect(screen.queryByRole("dialog", { name: "独立层弹窗" })).not.toBeInTheDocument();
  });
});

describe("Modal focus", () => {
  afterEach(cleanup);

  it("moves focus into the dialog, keeps Tab inside, and returns focus on close", () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    const dialog = (open: boolean) => (
      <Modal open={open} onClose={() => undefined}>
        <button>第一个</button>
        <button autoFocus>最后一个</button>
      </Modal>
    );
    const view = render(dialog(true));
    expect(screen.getByText("最后一个")).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Tab" });
    expect(screen.getByText("第一个")).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Tab", shiftKey: true });
    expect(screen.getByText("最后一个")).toHaveFocus();
    view.rerender(dialog(false));
    expect(opener).toHaveFocus();
    opener.remove();
  });
});

describe("Modal Escape", () => {
  afterEach(cleanup);

  it("closes only the topmost dialog", () => {
    const outer = vi.fn();
    const inner = vi.fn();
    render(
      <>
        <Modal open onClose={outer}>外层</Modal>
        <Modal open onClose={inner}>内层</Modal>
      </>,
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(inner).toHaveBeenCalledTimes(1);
    expect(outer).not.toHaveBeenCalled();
  });

  it("ignores Escape while IME composition is active", () => {
    const onClose = vi.fn();
    render(<Modal open onClose={onClose}>弹窗</Modal>);
    fireEvent.keyDown(window, { key: "Escape", isComposing: true });
    fireEvent.keyDown(window, { key: "Escape", keyCode: 229 });
    expect(onClose).not.toHaveBeenCalled();
  });
});
