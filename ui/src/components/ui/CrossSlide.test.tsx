import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CrossSlide } from "./CrossSlide";

const ANIMATION_END = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";

describe("CrossSlide", () => {
  afterEach(cleanup);

  it("overlaps exiting and entering layers directionally without remounting and cleans up after animationEnd", () => {
    const { rerender } = render(
      <CrossSlide activeKey="a" direction={0} layout="flow">
        <div>面板 A</div>
      </CrossSlide>,
    );
    const panelA = screen.getByText("面板 A");
    expect(panelA).toBeInTheDocument();

    rerender(
      <CrossSlide activeKey="b" direction={1} layout="flow">
        <div>面板 B</div>
      </CrossSlide>,
    );

    // 旧面板保留同一 DOM 实例并带退出类，新面板带入场类叠在其上
    expect(screen.getByText("面板 A")).toBe(panelA);
    const layerA = panelA.parentElement!;
    const layerB = screen.getByText("面板 B").parentElement!;
    expect(layerA).toHaveClass("cross-slide-out-left");
    expect(layerA).toHaveAttribute("aria-hidden", "true");
    expect(layerB).toHaveClass("cross-slide-in-right");

    // 动画结束后卸载旧层并移除新层过渡类，同时不重建新面板实例
    const panelB = screen.getByText("面板 B");
    fireEvent(layerB, new Event(ANIMATION_END, { bubbles: true }));
    expect(screen.queryByText("面板 A")).not.toBeInTheDocument();
    expect(screen.getByText("面板 B")).toBe(panelB);
    expect(panelB.parentElement).not.toHaveClass("cross-slide-in-right");
  });

  it("supports vertical axis transitions for sidebar sections", () => {
    const { rerender } = render(
      <CrossSlide activeKey="general" direction={0} axis="y" layout="fill">
        <div>通用</div>
      </CrossSlide>,
    );
    rerender(
      <CrossSlide activeKey="audio" direction={1} axis="y" layout="fill">
        <div>音频</div>
      </CrossSlide>,
    );
    expect(screen.getByText("通用").parentElement).toHaveClass("cross-slide-out-up");
    expect(screen.getByText("音频").parentElement).toHaveClass("cross-slide-in-down");
  });
});
