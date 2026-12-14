import "@testing-library/jest-dom/vitest";

// jsdom 默认 navigator.language 为 "en-US"；将测试环境默认系统语言固定为 zh-CN，
// 保持存量中文断言测试稳定，i18n 专项测试会显式覆盖 en / system 场景。
if (typeof navigator !== "undefined") {
  Object.defineProperty(navigator, "language", { value: "zh-CN", configurable: true });
  Object.defineProperty(navigator, "languages", { value: ["zh-CN", "zh"], configurable: true });
}

// jsdom 不实现 ResizeObserver，而 WebView2 里它是常规可用的 API。
// 补一个不会触发回调的空实现，让依赖它的组件能在测试里正常挂载。
if (!("ResizeObserver" in globalThis)) {
  class ResizeObserverStub implements ResizeObserver {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  globalThis.ResizeObserver = ResizeObserverStub;
}
