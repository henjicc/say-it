import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LocalRule } from "@/features/dictation/localRulesEngine";
import { LocalRulesEditor } from "./LocalRulesPanel";

function ControlledEditor({
  initialRules,
  onCommit,
}: {
  initialRules: LocalRule[];
  onCommit: (rules: LocalRule[]) => void;
}) {
  const [rules, setRules] = useState(initialRules);
  return (
    <LocalRulesEditor
      rules={rules}
      showPreview={false}
      onChangeRules={(_actionKey, updater) => {
        setRules((current) => {
          const next = updater(current);
          onCommit(next);
          return next;
        });
      }}
    />
  );
}

describe("LocalRulesEditor 输入草稿与中文输入法兼容", () => {
  afterEach(cleanup);

  it("编辑别名时保留末尾逗号与空格，失焦后再拆分提交", () => {
    const onCommit = vi.fn();
    render(
      <ControlledEditor
        initialRules={[
          {
            id: "r1",
            enabled: true,
            name: "",
            mode: "find",
            find: "苹果",
            pattern: "",
            flags: "gi",
            replacement: "Apple",
          },
        ]}
        onCommit={onCommit}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "设置别名与上下文黑名单" }));
    const aliasesInput = screen.getByPlaceholderText(/别名（逗号分隔/) as HTMLInputElement;

    fireEvent.change(aliasesInput, { target: { value: "大苹果, " } });
    expect(aliasesInput.value).toBe("大苹果, ");
    expect(onCommit).not.toHaveBeenCalled();

    fireEvent.change(aliasesInput, { target: { value: "大苹果, 红苹果" } });
    fireEvent.blur(aliasesInput);

    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit.mock.calls[0][0][0].aliases).toEqual(["大苹果", "红苹果"]);
    expect(aliasesInput.value).toBe("大苹果, 红苹果");
  });

  it("在组合态按回车不会提前失焦提交", () => {
    const onCommit = vi.fn();
    render(
      <ControlledEditor
        initialRules={[
          {
            id: "r1",
            enabled: true,
            name: "",
            mode: "find",
            find: "",
            pattern: "",
            flags: "gi",
            replacement: "",
          },
        ]}
        onCommit={onCommit}
      />,
    );

    const findInput = screen.getByPlaceholderText(/查找词/) as HTMLInputElement;
    findInput.focus();
    fireEvent.change(findInput, { target: { value: "ni'hao" } });
    fireEvent.keyDown(findInput, { key: "Enter", isComposing: true });
    expect(onCommit).not.toHaveBeenCalled();

    fireEvent.change(findInput, { target: { value: "你好" } });
    fireEvent.keyDown(findInput, { key: "Enter" });
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit.mock.calls[0][0][0].find).toBe("你好");
  });
});
