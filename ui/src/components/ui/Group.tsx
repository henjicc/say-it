import { cn } from "@/lib/cn";
import { RangeInput } from "./RangeInput";
import { SectionHeader } from "./SectionHeader";
import { HelpLabel } from "./Tooltip";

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

/** 渐进式披露子选项容器：挂在父开关下方，以极细左竖线表达从属层级。 */
export function SubRows({ className, children }: { className?: string; children: React.ReactNode }) {
  return (
    <div className={cn("mb-1 ml-2.5 mt-0.5 flex flex-col gap-0.5 border-l-2 border-[var(--color-line)] pl-3.5", className)}>
      {children}
    </div>
  );
}

/** 分组里的一行：左侧名称，右侧控件。说明文字只走悬停提示。 */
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
  const text = <HelpLabel content={hint}>{label}</HelpLabel>;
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

/** 滑块行：左侧名称，右侧滑轨与当前数值。 */
export function SliderRow({
  label,
  hint,
  value,
  min,
  max,
  step,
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
  format: (value: number) => string;
  disabled?: boolean;
  onChange: (value: number) => void;
}) {
  return (
    <Row label={label} hint={hint} disabled={disabled}>
      <div className={cn(ROW_CONTROL_W, "flex items-center gap-2.5")}>
        <RangeInput className="flex-1" ariaLabel={label} min={min} max={max} step={step} value={value} disabled={disabled} onChange={onChange} />
        <span className="w-11 text-right text-xs tabular-nums text-[var(--color-fg-muted)]">{format(value)}</span>
      </div>
    </Row>
  );
}
