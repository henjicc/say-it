import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { useT } from "@/i18n";
import { RangeInput } from "./RangeInput";
import { SectionHeader } from "./SectionHeader";
import { Tooltip } from "./Tooltip";

/** Row 右侧下拉框、录制框等主要控件的统一宽度（简单模式窄左栏里会通过 --row-control-w 收精炼）。 */
export const ROW_CONTROL_W = "w-[var(--row-control-w,16rem)]";

/**
 * 设置分组：纯留白无线排布，不包卡片框、不画行间横线；
 * 同组选项靠稳定行高与悬停微亮行条对齐，分组之间靠呼吸留白与小标题区分。
 */
export function Group({
  title,
  description,
  right,
  className,
  children,
}: {
  title?: React.ReactNode;
  description?: React.ReactNode;
  right?: React.ReactNode;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <section className={cn("flex flex-col gap-1.5", className)}>
      {title && <SectionHeader title={title} description={description} right={right} />}
      <div className="flex flex-col gap-0.5">
        {children}
      </div>
    </section>
  );
}

/** 渐进式披露子选项容器：与父项同左对齐平铺展示，不再缩进或画左竖线。 */
export function SubRows({ className, children }: { className?: string; children: React.ReactNode }) {
  return (
    <div className={cn("flex flex-col gap-0.5", className)}>
      {children}
    </div>
  );
}

/** 渐进式披露平滑展开容器：开关切换时平滑展开/收起高度与不透明度，避免画面生硬跳动或闪烁。 */
export function Reveal({
  open,
  className,
  children,
}: {
  open: boolean;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <div
      aria-hidden={!open}
      inert={!open || undefined}
      className={cn(
        "-mx-2 grid transition-[grid-template-rows,opacity] duration-[180ms] ease-[var(--ease-out)]",
        open ? "grid-rows-[1fr] opacity-100" : "pointer-events-none grid-rows-[0fr] opacity-0",
        className,
      )}
    >
      <div className="min-h-0 overflow-hidden px-2">
        <div className="flex flex-col gap-0.5">{children}</div>
      </div>
    </div>
  );
}

/** 分组里的一行：左侧名称，右侧控件。说明文字只在悬停或聚焦名称区域时显示。 */
export function Row({
  label,
  hint,
  controlId,
  labelAside,
  message,
  disabled,
  className,
  children,
}: {
  label: React.ReactNode;
  hint?: React.ReactNode;
  controlId?: string;
  /** 紧跟在名称后面的链接等小操作；放在 label 元素之外，不并入控件的可访问名称。 */
  labelAside?: React.ReactNode;
  /** 必须立即可见的错误或状态，显示在本行下方；读屏语义（status/alert）由调用方在内容上声明。 */
  message?: React.ReactNode;
  disabled?: boolean;
  className?: string;
  children?: React.ReactNode;
}) {
  // 悬停热区由 .ui-help-label::before 外扩，不影响文字盒模型宽度，避免意外折行。
  const text = hint ? (
    <Tooltip content={hint}>
      <span tabIndex={0} className="ui-help-label">
        {label}
      </span>
    </Tooltip>
  ) : label;
  return (
    <div className={cn("-mx-2 flex flex-col justify-center rounded-[var(--radius-sm)] px-2 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]", disabled && "opacity-50", className)}>
      <div className="flex min-h-[42px] items-center justify-between gap-4 py-1">
        <div className="flex min-w-0 items-center gap-3">
          {controlId ? (
            <label htmlFor={controlId} className="min-w-0 text-[13.5px] text-[var(--color-fg)]">{text}</label>
          ) : (
            <span className="min-w-0 text-[13.5px] text-[var(--color-fg)]">{text}</span>
          )}
          {labelAside && <span className="flex-none text-[13px]">{labelAside}</span>}
        </div>
        {/* data-row-controls：行内的下拉框与快捷键录制按「值」显示，不画框，见 index.css。 */}
        {children && <div data-row-controls className="flex min-w-0 flex-none items-center justify-end gap-2">{children}</div>}
      </div>
      {message && <div className="pb-2 text-xs text-[var(--color-fg-subtle)]">{message}</div>}
    </div>
  );
}

function stepDecimals(step: number) {
  const text = String(step);
  const dot = text.indexOf(".");
  return dot === -1 ? 0 : text.length - dot - 1;
}

function snapAndClamp(raw: number, min: number, max: number, step: number) {
  const clamped = Math.max(min, Math.min(max, raw));
  const decimals = stepDecimals(step);
  const snapped = step > 0 ? Math.round((clamped - min) / step) * step + min : clamped;
  return Number(Math.max(min, Math.min(max, snapped)).toFixed(decimals));
}

function formatEditableNumber(value: number, scale: number, step: number) {
  const scaled = value * scale;
  const decimals = Math.min(4, Math.max(0, stepDecimals(step * scale)));
  return Number(scaled.toFixed(decimals)).toString();
}

/** 滑块行：支持双击滑块恢复默认、单击右侧数值原地手动输入精确值。 */
export function SliderRow({
  label,
  hint,
  value,
  min,
  max,
  step,
  defaultValue,
  inputScale = 1,
  format,
  disabled = false,
  onChange,
}: {
  label: string;
  hint?: React.ReactNode;
  value: number;
  min: number;
  max: number;
  step: number;
  /** 双击滑块时恢复到的默认值。 */
  defaultValue?: number;
  /** 展示数值相对存储值的比例（例如存储 30 表示 3.0% 时传 0.1，存储 5000ms 表示 5s 时传 0.001）。 */
  inputScale?: number;
  format: (value: number) => string;
  disabled?: boolean;
  onChange: (value: number) => void;
}) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!editing) return;
    const el = inputRef.current;
    if (el) {
      el.focus();
      el.select();
    }
  }, [editing]);

  const startEdit = () => {
    if (disabled) return;
    setDraft(formatEditableNumber(value, inputScale, step));
    setEditing(true);
  };

  const commit = () => {
    setEditing(false);
    const parsed = Number.parseFloat(draft.replace(/[^\d.+-]/g, ""));
    if (!Number.isFinite(parsed)) return;
    const raw = inputScale !== 0 ? parsed / inputScale : parsed;
    const next = snapAndClamp(raw, min, max, step);
    if (next !== value) onChange(next);
  };

  const resetDefault = () => {
    if (disabled || defaultValue === undefined) return;
    if (defaultValue !== value) onChange(defaultValue);
  };

  return (
    <Row label={label} hint={hint} disabled={disabled}>
      <div className={cn(ROW_CONTROL_W, "flex items-center gap-2")}>
        <RangeInput
          className="flex-1"
          ariaLabel={label}
          min={min}
          max={max}
          step={step}
          value={value}
          disabled={disabled}
          title={defaultValue !== undefined ? t("common.slider.doubleClickReset") : undefined}
          onDoubleClick={defaultValue !== undefined ? resetDefault : undefined}
          onChange={onChange}
        />
        {editing ? (
          <input
            ref={inputRef}
            type="text"
            inputMode="decimal"
            aria-label={t("common.slider.valueInputAria", { label })}
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            onBlur={commit}
            onKeyDown={(event) => {
              if (isImeComposing(event)) return;
              if (event.key === "Enter") {
                event.preventDefault();
                commit();
              } else if (event.key === "Escape") {
                event.preventDefault();
                setEditing(false);
              }
            }}
            className="h-[22px] w-14 rounded-[var(--radius-xs)] border border-[var(--color-accent)] bg-[var(--color-surface)] px-1 text-right text-xs tabular-nums text-[var(--color-fg)] outline-none"
          />
        ) : (
          <button
            type="button"
            disabled={disabled}
            title={t("common.slider.clickToEdit")}
            aria-label={t("common.slider.valueButtonAria", { label, value: format(value) })}
            onClick={startEdit}
            className="h-[22px] min-w-[3.25rem] cursor-text rounded-[var(--radius-xs)] px-1 text-right text-xs tabular-nums text-[var(--color-fg-muted)] transition-colors hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)] disabled:cursor-not-allowed"
          >
            {format(value)}
          </button>
        )}
      </div>
    </Row>
  );
}
