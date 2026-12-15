import type { KeyboardEvent as ReactKeyboardEvent } from "react";

/**
 * 判断当前键盘事件是否处于输入法（IME）组合态。
 *
 * macOS WebView 在回车确认候选词时 `isComposing` 可能已为 false，但 `keyCode` 仍为 229；
 * Windows WebView2 同样会在组合态上报 `isComposing === true` 或 `keyCode === 229`。
 */
export function isImeComposing(
  event: KeyboardEvent | ReactKeyboardEvent<HTMLElement>,
): boolean {
  const native = "nativeEvent" in event ? event.nativeEvent : event;
  return native.isComposing || native.keyCode === 229;
}
